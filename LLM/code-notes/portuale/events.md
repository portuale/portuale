# crates/portuale/src/events.rs
The structured events the emerge flow emits beside its text output; `merge_start`/`merge_done` bracket a package's file and VDB writes.

## merge_start and merge_done

Added for #993 S0b (owner chose (c) in
`LLM/evidence/02.993/STOP-merge-detection.md`): the agent needs a real marker
for "this job is writing `$ROOT`", because `pkg_start`..`pkg_done` covers the
whole source build and an unmerge emitted nothing.

Shapes, on the same `PORTUALE_EVENT_FD` stream as #983:

```
{"ev":"merge_start","cpv":"<category>/<pf>"}
{"ev":"merge_done","cpv":"<category>/<pf>"}
```

The bracket is deliberately the **file and VDB writes**, not the build and not
the post-install hooks:

- `merge_start` fires immediately after the `-MERGING-<pf>` temporary is
  created and immediately before `pkg_preinst` (`pkg_prerm` for an unmerge).
- `merge_done` fires immediately after the VDB entry is published (or
  retired), before `pkg_postinst` (`pkg_postrm`). A failed `postinst` is
  outside the bracket on purpose: the files and VDB are already consistent, so
  the job is no longer mid-merge and a forced kill is no longer dangerous.
- A hung build stays outside the bracket, so a client can force-kill it; a
  hung `postinst` also stays outside, for the reason above.

### Emission sites

- `ebuild_merge/after_install.rs` `merge_after_install`: `MergeBracket::start`
  after `create_vdb_tmp`, `finish` right after `publish_merged_entry`. This is
  the source merge.
- `ebuild_merge/from_binpkg.rs`: `MergeBracket::start` after `create_vdb_tmp`
  in `merge_binpkg`, the bracket travels in `MergeBinpkgFinishArgs`, and
  `merge_binpkg_finish` calls `finish` right after `publish_merged_entry`.
- `ebuild_merge/after_install.rs` `unmerge_one_installed`: the path
  `emerge --unmerge` and `emerge --depclean` actually take (via
  `pretend/removal/unmerge.rs` `execute_unmerge`). The bracket is opened only
  for a standalone unmerge (`deferred_delete.is_none() && !is_replacement`):
  the replace loop's same-slot unmerge already runs inside the replacing
  package's bracket, and a deferred delete is committed by the caller.
- `ebuild_unmerge.rs` `run_unmerge`: the `ebuild unmerge` applet path. Start
  after the "not installed" check, before `pkg_prerm`; finish after
  `retire_entry`.

The brief's line anchors named only `run_unmerge` for the unmerge, but the
real `emerge --unmerge` capture showed no events until `unmerge_one_installed`
was bracketed too; `run_unmerge` is used by the `ebuild` applet, not by
`emerge -C`/`--depclean`.

### Why a guard instead of two bare calls

`MergeBracket` closes the bracket on `finish` **and** on drop. Without the
drop, an error after `merge_start` (a failed `pkg_preinst`, a full disk during
`merge_tree`, a failed `retire_entry`) would leave the cpv looking like it is
still merging for the rest of the run; a later forced kill would then be
refused for a merge that is not happening. The cost is that `merge_done` on a
failure means "this attempt stopped writing", not "the merge succeeded": the
caller's `pkg_done` carries `ok`, and a failed unmerge can leave the VDB entry
in place. One pair per attempt is what the agent bounds its per-cpv set with;
a retry opens its own pair.

A run without a sink allocates nothing extra: `start` checks
`progress::has_sink()` before it keeps the cpv, and the line-shape unit tests
(`merge_boundary_line_shapes`) go through `write_with` like the other events.

No existing line changed: the added lines contain `merge_start`/`merge_done`
and the same `cpv` spelling (`category/pf`) `pkg_start`/`pkg_done` use.

## RemoteErrorReason and the remote_* emit helpers

- The closed reason enum for `remote_error`: `unreachable`, `clock_skew`,
  `ledger_mismatch`, `no_writable_binary_dir`, `arch_mismatch`,
  `host_key_changed`, `other`, with the `as_str` spelling the line carries.
  An unknown failure emits `other`, never an invented reason.
- `classify_remote_error` order: the host-key sentences first (they ride
  inside an `unreachable:`-shaped report), then the `unreachable:` marker,
  then the clock, ledger, binary-dir and architecture gate strings, else
  `other`.
- Per-site mapping choices for the `Err(String)` producers: `pull_file` and
  the ledger read classify from the typed `code` + `stderr` at the failure
  point (no message matching); `send_bytes`, `client_file_digest` and
  `install_client_binary` surface only as opaque strings in `plan.rs`, so
  those sites match on the `unreachable:` marker the producers already
  emit. The clock-skew reason matches on the gate's detail string because
  the typed check lives in `preflight.rs`, outside this slice's file list.
- `remote_fail` emits the classified reason and returns the message
  unchanged, so fallible call sites keep their `?` shape.
