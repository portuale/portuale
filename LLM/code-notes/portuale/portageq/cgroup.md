# crates/portuale/src/portageq/cgroup.rs
The cgroup-v2 accounting reader behind observability `resources` objects.

## module
- Backlog #925 S1. Mirrors `lib/portage/util/cgroup.py` `read_stats` (one
  leaf dir, every counter optional) and carries the units the `resources`
  object uses: `cpu_usec` from `cpu.stat`'s `usage_usec` (microseconds),
  `memory.current` / `memory.peak` / `memory.swap.current` /
  `memory.swap.peak` / `memory.zswap.current` (bytes, non-numeric `max`
  absent), `io.stat`'s per-device `rbytes`/`wbytes` summed. Every read is a
  single `std::fs::read_to_string`, errors resolve to absent, nothing
  blocks or sleeps, no dependency is added.
- Anchor: `/sys/fs/cgroup/portage`, Portage `_detect_portage_root`'s usual
  value; `emerge-<pid>` is the invocation cgroup, its leaves are per-cpv
  (this reader takes the invocation level; a per-build leaf path is the
  writer's concern).
- `read_resources` stays `#[allow(dead_code)]`: S2 wired the *rendering*
  half only (`jobs.rs`), and the writer publishes no task rows yet
  (`monitor.rs`'s `render_snapshot` emits `tasks: []`), so no task can
  carry the object. It becomes live when per-task rows land (#951).

## struct Resources
- One field per `read_stats` key, `Option<u64>`, `Debug/Clone/Default/
  PartialEq/Eq` so tests compare whole structs. `is_empty` is the "no
  counter at all" predicate: `read_dir` returns `None` rather than an
  all-`None` struct, so a producer can omit the JSON object.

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

## tests
- `cgroup_reads_cpu_mem_io` (hand-written fixture dir in `/tmp/opencode`:
  every file, `memory.swap.peak` = `max` absent, two devices summed,
  zero-valued current) and `cgroup_missing_files_give_none` (absent dir and
  empty dir both `None`). S0 evidence: `LLM/evidence/02.925/`.
