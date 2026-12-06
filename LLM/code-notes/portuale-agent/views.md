# crates/portuale-agent/src/views.rs
Terminal views: windows over a job's frozen rows and its active screen.

## struct OpenJobs / fn open_jobs
- The accessor returns a guard, not just a `HashSet`, because the set must stay true while retention acts on it. With a plain snapshot a client could open a view on a job between the snapshot and `remove_dir_all`, and the session would then be reading a directory that no longer exists.
- `jobs()` allocates the set lazily. Retention is the only caller and it runs once per dispatch, so the allocation is cheaper than keeping a derived set in the registry.
- The guard holds the registry mutex, which means retention must take it before the runner's state lock. That is also the order `produce` uses when a frame asks for the live emulator, so the two paths cannot deadlock.
