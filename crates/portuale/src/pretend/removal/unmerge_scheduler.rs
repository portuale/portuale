//! Parallel unmerge scheduling and its symlink-to-directory dependency edges.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// One failed unmerge: its cpv, exit code and optional build log.
#[derive(Debug, Clone)]
pub(crate) struct UnmergeFailure {
    pub(crate) cpv: String,
    pub(crate) returncode: i32,
    pub(crate) log_path: Option<PathBuf>,
}

/// What one worker returned for a package.
pub(crate) struct UnmergeTaskResult {
    pub(crate) status: Result<(), String>,
    /// The task's exit code; read only when `status` is an error.
    pub(crate) returncode: i32,
    pub(crate) log_path: Option<PathBuf>,
}

/// Schedules a set of cpvs to unmerge in parallel, waiting for each package's
/// prerequisites. `deps` maps a cpv to the cpvs it waits for; a dependency on
/// a package outside `cpvs` is followed through to its own selected
/// prerequisites. After a failure no more packages start, and the running
/// ones finish first.
/// Portage: _emerge/UnmergeScheduler.py, UnmergeScheduler
pub(crate) struct UnmergeScheduler {
    order: Vec<String>,
    waiting: BTreeMap<String, BTreeSet<String>>,
    waiters: HashMap<String, Vec<String>>,
    ready: VecDeque<String>,
    started: HashSet<String>,
    pub(crate) failures: Vec<UnmergeFailure>,
}

impl UnmergeScheduler {
    /// Builds the prerequisite sets and the initially ready cpvs.
    /// `deps` is assumed cycle-free.
    pub(crate) fn new(cpvs: &[String], deps: &BTreeMap<String, BTreeSet<String>>) -> Self {
        let selected: HashSet<&str> = cpvs.iter().map(String::as_str).collect();
        let mut expanded: HashMap<String, BTreeSet<String>> = HashMap::new();
        let mut visiting: HashSet<String> = HashSet::new();

        fn prerequisites(
            cpv: &str,
            selected: &HashSet<&str>,
            deps: &BTreeMap<String, BTreeSet<String>>,
            expanded: &mut HashMap<String, BTreeSet<String>>,
            visiting: &mut HashSet<String>,
        ) -> BTreeSet<String> {
            if let Some(cached) = expanded.get(cpv) {
                return cached.clone();
            }
            if !visiting.insert(cpv.to_string()) {
                return BTreeSet::new();
            }
            let mut result = BTreeSet::new();
            if let Some(prereqs) = deps.get(cpv) {
                for dep in prereqs {
                    if selected.contains(dep.as_str()) {
                        result.insert(dep.clone());
                    } else {
                        result.extend(prerequisites(dep, selected, deps, expanded, visiting));
                    }
                }
            }
            visiting.remove(cpv);
            expanded.insert(cpv.to_string(), result.clone());
            result
        }

        let mut waiting = BTreeMap::new();
        for cpv in cpvs {
            let prereqs = prerequisites(cpv, &selected, deps, &mut expanded, &mut visiting);
            waiting.insert(cpv.clone(), prereqs);
        }
        let mut waiters: HashMap<String, Vec<String>> = HashMap::new();
        for cpv in cpvs {
            for prereq in &waiting[cpv] {
                waiters.entry(prereq.clone()).or_default().push(cpv.clone());
            }
        }
        let ready = cpvs
            .iter()
            .filter(|cpv| waiting[*cpv].is_empty())
            .cloned()
            .collect();
        Self {
            order: cpvs.to_vec(),
            waiting,
            waiters,
            ready,
            started: HashSet::new(),
            failures: Vec::new(),
        }
    }

    /// The cpvs never started, in input order.
    pub(crate) fn remaining(&self) -> Vec<String> {
        self.order
            .iter()
            .filter(|cpv| self.waiting.contains_key(*cpv) && !self.started.contains(*cpv))
            .cloned()
            .collect()
    }

    #[cfg(test)]
    fn waiting_for(&self, cpv: &str) -> &BTreeSet<String> {
        &self.waiting[cpv]
    }

    #[cfg(test)]
    fn ready_cpvs(&self) -> Vec<String> {
        self.ready.iter().cloned().collect()
    }

    fn pop_ready(&mut self) -> Option<String> {
        let cpv = self.ready.pop_front()?;
        self.started.insert(cpv.clone());
        Some(cpv)
    }

    fn task_exited(&mut self, cpv: &str, result: UnmergeTaskResult) {
        match result.status {
            Ok(()) => {
                if let Some(waiting) = self.waiters.remove(cpv) {
                    for waiter in waiting {
                        if let Some(prereqs) = self.waiting.get_mut(&waiter) {
                            prereqs.remove(cpv);
                            if prereqs.is_empty() {
                                self.ready.push_back(waiter);
                            }
                        }
                    }
                }
            }
            Err(_) => self.failures.push(UnmergeFailure {
                cpv: cpv.to_string(),
                returncode: result.returncode,
                log_path: result.log_path,
            }),
        }
    }
}

/// Runs `worker` for each ready cpv, up to `max_jobs` at once (`usize::MAX`
/// means a bare `--jobs`) and gated by `load_average`; `on_start` receives
/// each cpv when it is dispatched.
pub(crate) fn run_unmerge_scheduler<F>(
    scheduler: &mut UnmergeScheduler,
    max_jobs: usize,
    load_average: Option<f64>,
    on_start: &(dyn Fn(&str) + Sync),
    worker: &F,
) where
    F: Fn(&str) -> UnmergeTaskResult + Sync,
{
    let unlimited = mrg_director::UnlimitedPolicy::new(load_average);
    let capped = mrg_director::LoadAwarePolicy::new(max_jobs, load_average);
    let policy: &dyn mrg_director::SchedulerPolicy = if max_jobs == usize::MAX {
        &unlimited
    } else {
        &capped
    };
    let (tx, rx) = mpsc::channel::<(String, UnmergeTaskResult)>();
    let mut halted = !scheduler.failures.is_empty();
    let mut in_flight = 0usize;
    std::thread::scope(|scope| {
        loop {
            while !halted
                && in_flight < policy.max_jobs()
                && policy.should_start(in_flight, crate::emerge_build::system_loadavg_1min())
            {
                let Some(cpv) = scheduler.pop_ready() else {
                    break;
                };
                on_start(&cpv);
                let tx = tx.clone();
                let worker_cpv = cpv.clone();
                scope.spawn(move || {
                    let result = worker(&worker_cpv);
                    let _ = tx.send((worker_cpv, result));
                });
                in_flight += 1;
            }
            if in_flight == 0 {
                break;
            }
            let (cpv, result) = rx.recv().expect("a worker result");
            in_flight -= 1;
            if result.status.is_err() {
                halted = true;
            }
            scheduler.task_exited(&cpv, result);
        }
    });
}

/// Makes the owner of a symlink to a directory wait for every other selected
/// package with files beneath it, unless that package already waits for the
/// owner.
/// Portage: _emerge/UnmergeScheduler.py, _symlink_deps
pub(crate) fn symlink_deps(
    root: &Path,
    cpvs: &[String],
    deps: &BTreeMap<String, BTreeSet<String>>,
) -> BTreeMap<String, BTreeSet<String>> {
    let db = portage_vdb::for_root(root);
    let mut contents: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for cpv in cpvs {
        let Some((category, pf)) = cpv.split_once('/') else {
            continue;
        };
        let key = portage_vdb::EntryKey::new(category, pf);
        let text = db
            .read_file(&key, "CONTENTS")
            .ok()
            .flatten()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        let entries = portage_vdb::paths(&text)
            .map(|(kind, path)| (path.to_string(), kind.to_string()))
            .collect();
        contents.insert(cpv.clone(), entries);
    }
    let mut link_owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (cpv, entries) in &contents {
        for (path, kind) in entries {
            let live = root.join(path.trim_start_matches('/'));
            if kind == "sym" && std::fs::metadata(&live).is_ok_and(|m| m.is_dir()) {
                link_owners
                    .entry(path.clone())
                    .or_default()
                    .insert(cpv.clone());
            }
        }
    }
    if link_owners.is_empty() {
        return deps.clone();
    }
    let mut memo: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let owners_above =
        |path: &str, memo: &mut BTreeMap<String, BTreeSet<String>>| -> BTreeSet<String> {
            fn walk(
                path: &str,
                link_owners: &BTreeMap<String, BTreeSet<String>>,
                memo: &mut BTreeMap<String, BTreeSet<String>>,
            ) -> BTreeSet<String> {
                if let Some(cached) = memo.get(path) {
                    return cached.clone();
                }
                let mut owners = match Path::new(path).parent() {
                    Some(parent) if !parent.as_os_str().is_empty() && parent != Path::new(path) => {
                        walk(&parent.to_string_lossy(), link_owners, memo)
                    }
                    _ => BTreeSet::new(),
                };
                if let Some(at_path) = link_owners.get(path) {
                    owners.extend(at_path.iter().cloned());
                }
                memo.insert(path.to_string(), owners.clone());
                owners
            }
            walk(path, &link_owners, memo)
        };
    let mut out = deps.clone();
    fn waits_for(deps: &BTreeMap<String, BTreeSet<String>>, from: &str, target: &str) -> bool {
        let mut stack = vec![from.to_string()];
        let mut seen: HashSet<String> = HashSet::new();
        while let Some(cpv) = stack.pop() {
            if cpv == target {
                return true;
            }
            if !seen.insert(cpv.clone()) {
                continue;
            }
            if let Some(prereqs) = deps.get(&cpv) {
                stack.extend(prereqs.iter().cloned());
            }
        }
        false
    }
    for cpv in cpvs {
        let parents: BTreeSet<String> = contents
            .get(cpv)
            .into_iter()
            .flatten()
            .filter_map(|(path, _)| {
                Path::new(path)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
            })
            .collect();
        let mut owners = BTreeSet::new();
        for parent in parents {
            owners.extend(owners_above(&parent, &mut memo));
        }
        owners.remove(cpv);
        for owner in owners {
            if !waits_for(&out, cpv, &owner) {
                out.entry(owner).or_default().insert(cpv.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use portage_util::TempDir;

    #[test]
    fn prerequisites_follow_unselected_packages_and_keep_input_ready_order() {
        let deps = BTreeMap::from([
            ("B".to_string(), BTreeSet::from(["A".to_string()])),
            ("X".to_string(), BTreeSet::from(["B".to_string()])),
            (
                "C".to_string(),
                BTreeSet::from(["X".to_string(), "D".to_string()]),
            ),
            ("E".to_string(), BTreeSet::from(["D".to_string()])),
        ]);
        let cpvs: Vec<String> = ["A", "D", "E", "C"].into_iter().map(String::from).collect();
        let scheduler = UnmergeScheduler::new(&cpvs, &deps);
        assert_eq!(scheduler.waiting_for("A"), &BTreeSet::<String>::new());
        assert_eq!(scheduler.waiting_for("D"), &BTreeSet::<String>::new());
        assert_eq!(
            scheduler.waiting_for("E"),
            &BTreeSet::from(["D".to_string()])
        );
        assert_eq!(
            scheduler.waiting_for("C"),
            &BTreeSet::from(["A".to_string(), "D".to_string()])
        );
        assert_eq!(scheduler.ready_cpvs(), vec!["A", "D"]);
    }

    #[test]
    fn a_failure_stops_new_work_and_reports_what_never_started() {
        let deps = BTreeMap::from([
            ("B".to_string(), BTreeSet::from(["A".to_string()])),
            ("C".to_string(), BTreeSet::from(["B".to_string()])),
        ]);
        let cpvs: Vec<String> = ["A", "B", "C"].into_iter().map(String::from).collect();
        let mut scheduler = UnmergeScheduler::new(&cpvs, &deps);
        let worker = |cpv: &str| UnmergeTaskResult {
            status: if cpv == "B" {
                Err("failed".to_string())
            } else {
                Ok(())
            },
            returncode: 7,
            log_path: Some(PathBuf::from("/tmp/unmerge.log")),
        };
        run_unmerge_scheduler(&mut scheduler, 2, None, &|_| {}, &worker);
        assert_eq!(scheduler.failures.len(), 1);
        assert_eq!(scheduler.failures[0].cpv, "B");
        assert_eq!(scheduler.failures[0].returncode, 7);
        assert_eq!(scheduler.remaining(), vec!["C"]);
    }

    #[test]
    fn symlink_deps_make_the_link_owner_wait_for_files_beneath_it() {
        let tmp = TempDir::new("unmerge-symlink-deps");
        let root = tmp.path();
        std::fs::create_dir_all(root.join("real")).unwrap();
        std::os::unix::fs::symlink("real", root.join("link")).unwrap();
        let entries = [
            ("A-1", "sym /link -> real 1\n"),
            ("B-1", "obj /link/x abc 1\n"),
            ("C-1", "obj /link/y abc 1\n"),
            ("D-1", "obj /link/z abc 1\n"),
            ("E-1", "obj /real/w abc 1\n"),
        ];
        for (pf, contents) in entries {
            let entry = root.join("var/db/pkg/dev-libs").join(pf);
            std::fs::create_dir_all(&entry).unwrap();
            std::fs::write(entry.join("CONTENTS"), contents).unwrap();
        }
        let cpv = |name: &str| format!("dev-libs/{name}-1");
        let cpvs: Vec<String> = ["A", "B", "C", "D", "E"].map(cpv).to_vec();
        let deps = BTreeMap::from([
            (cpv("B"), BTreeSet::from([cpv("A")])),
            (cpv("D"), BTreeSet::from(["dev-libs/X-1".to_string()])),
            ("dev-libs/X-1".to_string(), BTreeSet::from([cpv("A")])),
        ]);
        let got = symlink_deps(root, &cpvs, &deps);
        let expected = BTreeMap::from([
            (cpv("A"), BTreeSet::from([cpv("C")])),
            (cpv("B"), BTreeSet::from([cpv("A")])),
            (cpv("D"), BTreeSet::from(["dev-libs/X-1".to_string()])),
            ("dev-libs/X-1".to_string(), BTreeSet::from([cpv("A")])),
        ]);
        assert_eq!(got, expected);
    }
}
