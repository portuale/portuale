//! Parallel unmerge scheduling.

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
                returncode: 1,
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
            log_path: Some(PathBuf::from("/tmp/unmerge.log")),
        };
        run_unmerge_scheduler(&mut scheduler, 2, None, &|_| {}, &worker);
        assert_eq!(scheduler.failures.len(), 1);
        assert_eq!(scheduler.failures[0].cpv, "B");
        assert_eq!(scheduler.remaining(), vec!["C"]);
    }
}
