//! Pruning the job directories of jobs that ended long ago.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use portuale_agent_proto::{JobId, JobState};

use crate::meta::{self, JobMeta};

/// How many finished jobs to keep and how long to keep them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    /// The newest finished jobs that are always kept.
    pub keep_jobs: usize,
    /// The age, in days, after which a finished job may be removed.
    pub keep_days: u64,
}

/// One job directory the scan found finished.
struct Finished {
    job: JobId,
    ended_ms: u64,
    /// Whether this state may be pruned; `orphaned` may still be running.
    removable: bool,
}

impl Finished {
    /// Whether `state` is over, and whether retention may remove it.
    fn from_record(job: JobId, record: &JobMeta) -> Option<Self> {
        let removable = matches!(
            record.state,
            JobState::Done | JobState::Failed | JobState::Cancelled
        );
        if !removable && record.state != JobState::Orphaned {
            return None;
        }
        Some(Self {
            job,
            ended_ms: record.ended_at_ms.unwrap_or(record.created_at_ms),
            removable,
        })
    }
}

/// Remove the job directories `rule` no longer keeps.
///
/// A job is removed only when it finished, it is not in `live`, it ended more
/// than `rule.keep_days` before `now`, and it is not among the newest
/// `rule.keep_jobs` finished jobs. Anything this function cannot read is left
/// in place.
///
/// # Errors
///
/// Returns the error that stops the job root from being listed. A directory
/// that cannot be read or removed is otherwise skipped.
pub fn prune(
    jobs_dir: &Path,
    live: &HashSet<JobId>,
    now: SystemTime,
    rule: &Retention,
) -> io::Result<Vec<JobId>> {
    let now_ms = now
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default();
    let cutoff_ms = rule.keep_days.saturating_mul(24 * 60 * 60 * 1000);

    let mut finished = Vec::new();
    for entry in fs::read_dir(jobs_dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        // A symlink is never followed, so it can neither name a job to delete
        // nor lead outside the job root.
        let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !metadata.file_type().is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let job = JobId::from(name);
        if !meta::valid_job_id(&job) {
            continue;
        }
        let Ok(record) = JobMeta::load(&jobs_dir.join(job.as_str())) else {
            continue;
        };
        if let Some(found) = Finished::from_record(job, &record) {
            finished.push(found);
        }
    }
    // Identifiers sort by age, so the first `keep_jobs` are the newest.
    finished.sort_by(|left, right| right.job.cmp(&left.job));

    let mut removed = Vec::new();
    for (rank, found) in finished.into_iter().enumerate() {
        if !found.removable || rank < rule.keep_jobs || live.contains(&found.job) {
            continue;
        }
        if now_ms.saturating_sub(found.ended_ms) <= cutoff_ms {
            continue;
        }
        let dir = jobs_dir.join(found.job.as_str());
        // The record may have changed since the scan; a job that is no longer
        // finished must survive.
        let Ok(record) = JobMeta::load(&dir) else {
            continue;
        };
        if !matches!(
            record.state,
            JobState::Done | JobState::Failed | JobState::Cancelled
        ) {
            continue;
        }
        if fs::remove_dir_all(&dir).is_ok() {
            removed.push(found.job);
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use portuale_agent_proto::{JobId, JobState, RunRequest};

    use super::{Retention, prune};
    use crate::meta::JobMeta;

    const DAY_MS: u64 = 24 * 60 * 60 * 1000;

    /// A scratch job root removed when the test ends.
    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(name: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "portuale-retention-{}-{name}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn id(at_ms: u64) -> String {
        format!("{at_ms:013}-0000000-000000")
    }

    fn request() -> RunRequest {
        RunRequest {
            argv: vec!["true".to_owned()],
            user_extra: None,
            cols: 80,
            rows: 24,
            env_allow: None,
        }
    }

    fn job(
        dir: &Path,
        name: &str,
        state: JobState,
        created_at_ms: u64,
        ended_at_ms: Option<u64>,
    ) -> JobId {
        let job = JobId::from(name);
        let job_dir = dir.join(name);
        fs::create_dir_all(&job_dir).unwrap();
        let mut record = JobMeta::queued(job.clone(), request(), Vec::new(), created_at_ms);
        record.state = state;
        record.ended_at_ms = ended_at_ms;
        record.save(&job_dir).unwrap();
        job
    }

    fn at(ms: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(ms)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    fn sorted(mut jobs: Vec<JobId>) -> Vec<JobId> {
        jobs.sort();
        jobs
    }

    #[test]
    fn prune_removes_oldest_beyond_the_count() {
        let dir = TestDir::new("count");
        let now = 100 * DAY_MS;
        let oldest = job(
            dir.path(),
            &id(1),
            JobState::Done,
            now - 90 * DAY_MS,
            Some(now - 89 * DAY_MS),
        );
        let older = job(
            dir.path(),
            &id(2),
            JobState::Failed,
            now - 80 * DAY_MS,
            Some(now - 79 * DAY_MS),
        );
        let newer = job(
            dir.path(),
            &id(3),
            JobState::Cancelled,
            now - 70 * DAY_MS,
            Some(now - 69 * DAY_MS),
        );
        let newest = job(
            dir.path(),
            &id(4),
            JobState::Done,
            now - 60 * DAY_MS,
            Some(now - 59 * DAY_MS),
        );

        let removed = prune(
            dir.path(),
            &HashSet::new(),
            at(now),
            &Retention {
                keep_jobs: 2,
                keep_days: 30,
            },
        )
        .unwrap();

        assert_eq!(sorted(removed), vec![oldest.clone(), older.clone()]);
        assert_eq!(
            names(dir.path()),
            vec![newer.to_string(), newest.to_string()]
        );
    }

    #[test]
    fn prune_keeps_young_jobs_even_beyond_the_count() {
        let dir = TestDir::new("young");
        let now = 100 * DAY_MS;
        for offset in 0..3 {
            job(
                dir.path(),
                &id(offset + 1),
                JobState::Done,
                now - DAY_MS,
                Some(now - DAY_MS),
            );
        }

        let removed = prune(
            dir.path(),
            &HashSet::new(),
            at(now),
            &Retention {
                keep_jobs: 1,
                keep_days: 30,
            },
        )
        .unwrap();

        assert!(removed.is_empty(), "{removed:?}");
        assert_eq!(names(dir.path()).len(), 3);
    }

    #[test]
    fn prune_spares_live_jobs() {
        let dir = TestDir::new("live");
        let now = 100 * DAY_MS;
        let running = job(dir.path(), &id(1), JobState::Running, now - DAY_MS, None);
        let queued = job(dir.path(), &id(2), JobState::Queued, now - DAY_MS, None);
        let viewed = job(
            dir.path(),
            &id(3),
            JobState::Done,
            now - DAY_MS,
            Some(now - DAY_MS),
        );
        let unused = job(
            dir.path(),
            &id(4),
            JobState::Done,
            now - DAY_MS,
            Some(now - DAY_MS),
        );
        let live = HashSet::from([running.clone(), queued.clone(), viewed.clone()]);

        let removed = prune(
            dir.path(),
            &live,
            at(now),
            &Retention {
                keep_jobs: 0,
                keep_days: 0,
            },
        )
        .unwrap();

        assert_eq!(removed, vec![unused.clone()]);
        let left = names(dir.path());
        for job in [running, queued, viewed] {
            assert!(left.contains(&job.to_string()), "{job} was removed");
        }
        assert!(!left.contains(&unused.to_string()), "{unused} survived");
    }

    #[test]
    fn prune_only_touches_well_formed_job_dirs() {
        let dir = TestDir::new("well-formed");
        let now = 100 * DAY_MS;
        let pruned = job(
            dir.path(),
            &id(1),
            JobState::Done,
            now - DAY_MS,
            Some(now - DAY_MS),
        );
        let bad_name = dir.path().join("not a job");
        fs::create_dir(&bad_name).unwrap();
        let stray = dir.path().join("stray.txt");
        fs::write(&stray, b"keep me").unwrap();
        let unreadable = dir.path().join(id(2));
        fs::create_dir(&unreadable).unwrap();
        fs::write(unreadable.join("meta.json"), b"not json").unwrap();
        let empty = dir.path().join(id(3));
        fs::create_dir(&empty).unwrap();
        let link = dir.path().join(id(4));
        std::os::unix::fs::symlink(dir.path().join(pruned.as_str()), &link).unwrap();

        let removed = prune(
            dir.path(),
            &HashSet::new(),
            at(now),
            &Retention {
                keep_jobs: 0,
                keep_days: 0,
            },
        )
        .unwrap();

        assert_eq!(removed, vec![pruned.clone()]);
        assert!(!dir.path().join(pruned.as_str()).exists());
        assert!(bad_name.is_dir());
        assert!(stray.is_file());
        assert!(unreadable.join("meta.json").is_file());
        assert!(empty.is_dir());
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the symlink was followed or removed"
        );
    }

    #[test]
    fn prune_never_removes_orphaned_jobs() {
        let dir = TestDir::new("orphaned");
        let now = 100 * DAY_MS;
        let orphaned = job(
            dir.path(),
            &id(1),
            JobState::Orphaned,
            now - 90 * DAY_MS,
            Some(now - 90 * DAY_MS),
        );

        let removed = prune(
            dir.path(),
            &HashSet::new(),
            at(now),
            &Retention {
                keep_jobs: 0,
                keep_days: 0,
            },
        )
        .unwrap();

        assert!(removed.is_empty(), "{removed:?}");
        assert!(dir.path().join(orphaned.as_str()).is_dir());
    }

    #[test]
    fn prune_falls_back_to_the_creation_time() {
        let dir = TestDir::new("created");
        let now = 100 * DAY_MS;
        let job = job(dir.path(), &id(1), JobState::Done, now - 90 * DAY_MS, None);

        let removed = prune(
            dir.path(),
            &HashSet::new(),
            at(now),
            &Retention {
                keep_jobs: 0,
                keep_days: 30,
            },
        )
        .unwrap();

        assert_eq!(removed, vec![job]);
    }
}
