# crates/portuale-agent/src/retention.rs
Pruning the job directories of jobs that ended long ago.

## struct Retention
- `keep_jobs` and `keep_days` are both lower bounds on what survives. A job is removable only when it is outside BOTH: older than the age limit and older than the newest `keep_jobs` finished jobs. Keeping either one protects it, which is why the integration test sets `keep_days: 0` (the default 30 days would keep every job a test can create).
- The struct is `Copy`, so `Shared` can hold it and the worker can read it without cloning.

## fn prune
- The scan reads each `meta.json`, but the state is re-read immediately before `remove_dir_all`, because a record can change between the scan and the removal. Only `done`, `failed` and `cancelled` are removable. `orphaned` is deliberately not: the wrapper may still be running, and the directory is the only thing that will record its status.
- The newest-`keep_jobs` cutoff counts orphaned records too. They occupy a slot they can never be removed from, which keeps a strict reading of "newest finished jobs" from deleting a job that another reading would keep. Erring towards keeping is the safe direction.
- `ended_at_ms` is the age anchor; a terminal record without one (an older agent, or a record closed before the field existed) falls back to `created_at_ms`.
- Fail closed: a symlink is skipped by `symlink_metadata` before anything is joined or followed, a name that is not `meta::valid_job_id` is skipped, and an unreadable or unparsable record is skipped. A directory this function cannot remove is skipped rather than turning the whole prune into an error.
- Identifiers sort by age (`ids::new_job_id` zero-pads every component), so the newest-first sort is a plain string comparison of the ids, not the timestamps.

## Caller contract
- The runner calls this with its state lock and the view table held. That is what makes `live` truthful for the whole check-and-remove: a queued job cannot start, a running job cannot be reclassified, and a view cannot open on a job between the check and `remove_dir_all`.
