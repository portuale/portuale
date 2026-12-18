# crates/portuale/src/portageq/cgroup.rs
The cgroup-v2 accounting reader, root/setup helpers and shared resource
formatting behind observability and `FEATURES=cgroup` summaries.

## module
- Backlog #925 S1 plus the 3.0.84 observability wave (prompts 1067/1069).
  Mirrors `lib/portage/util/cgroup.py`: `read_stats` (one leaf dir, every
  counter optional) and the units the `resources` object uses: `cpu_usec`
  from `cpu.stat`'s `usage_usec` (microseconds), `memory.current` /
  `memory.peak` / `memory.swap.current` / `memory.swap.peak` /
  `memory.zswap.current` (bytes, non-numeric `max` absent), `io.stat`'s
  per-device `rbytes`/`wbytes` summed. Every read is a single
  `std::fs::read_to_string`, errors resolve to absent, nothing blocks or
  sleeps, no dependency is added.
- The module is declared as `pub(crate) mod cgroup` from `portageq.rs` so
  `emerge_build/cgroup.rs` can reuse the reader and formatting helpers rather
  than parsing counters twice. `jobs.rs` imports `RESOURCE_FIELDS`,
  `cpu_seconds` and `human_bytes` from here; the reader's `resources` suffix
  and the build/install summary share one renderer.
- Anchor detection now follows Portage 3.0.84's `_detect_portage_root`:
  `/proc/self/cgroup`'s unified path is used when its subtree control or
  delegation can give our leaves all of `cpu`, `io` and `memory`, nesting
  under `<current>/portage`; otherwise `/sys/fs/cgroup/portage`.
- `available()` is root on cgroup v2 (`/sys/fs/cgroup/cgroup.controllers`),
  the same gate as Portage; `ensure_base` prepares a delegated anchor, creates
  the base and enables subtree controllers. The manager in
  `emerge_build/cgroup.rs` owns the `emerge-<pid>` level and leaf creation.
- `read_resources` (the old unwired helper) is gone; the manager reads leaves
  through `read_dir`.

## struct Resources
- One field per `read_stats` key, `Option<u64>`, `Debug/Clone/Default/
  PartialEq/Eq` so tests compare whole structs. `is_empty` is the "no
  counter at all" predicate: `read_dir` returns `None` rather than an
  all-`None` struct, so a producer can omit the JSON object.
- `freeze` mirrors Portage `_observability.freeze_resources`: drops the live
  gauges (`mem_current`, `mem_swap_current`, `mem_zswap_current`) and returns
  `None` when nothing remains. `render` produces Portage's `format_resources`
  pairs; `summary_message` wraps them as
  `=== Resource usage for {action} of {cpv}: {rendered}` or returns `None`.

## fn read_dir
- The fixture-testable half: `None` when the dir does not exist, else the
  eight counters read in one pass, `None` when nothing was found. `io.stat`
  is present only if at least one device line carried an `rbytes`/`wbytes`
  field; a zero total from such a line still counts (Portage: no I/O at all
  is a fact about the build). Reads saturate on sum, so a hostile counter
  cannot panic.

## fn read_int / read_keyed / read_io
- `read_int`: trimmed integer, `max` and garbage → `None`. `read_keyed`:
  flat `key value` stat files (`cpu.stat`), first match. `read_io`: skips
  tokens after the device id, accepts fields in any order, a missing field
  is `0`.

## manager helpers
- `sanitize_name` maps `[^A-Za-z0-9._+-]` to `_`; `leaf_path` joins
  `root/<sanitized cpv>`; `ensure_base`, `enable_subtree_control`, anchor
  preparation/migration, `cleanup_stale` (dead `emerge-<pid>` hierarchies
  removed, bare leaves rmdir'd, live pids spared) and `remove_tree`
  (`cgroup.kill` then recursive rmdir, best effort) mirror `cgroup.py`.
  Warnings use Portage's `!!! cgroup: ...` line; an unavailable cgroupfs is
  silent.

## tests
- `cgroup_reads_cpu_mem_io` (hand-written fixture dir in `/tmp/opencode`:
  every file, `memory.swap.peak` = `max` absent, two devices summed,
  zero-valued current) and `cgroup_missing_files_give_none` (absent dir and
  empty dir both `None`). S0 evidence: `LLM/evidence/02.925/`.
