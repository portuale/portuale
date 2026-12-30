# Portage quirks and suspected bugs

Portuale compares itself with Portage 3.0.84, which is a teacher and not a
specification. But knowing where Portage itself looks wrong has value: for users who hit the same
surprise, for upstream reports, and for deciding later whether to copy a quirk
or fix it. Every place where a Portage behaviour looks unintended gets an entry
here, whether or not portuale copies it.

**Version wording.** The host now has `sys-apps/portage-3.0.84-r1`. Each entry
names the version it was observed on. Entries written before 2026-10-24 used
the ebuild revision as the version; 3.0.83 entries say `3.0.83`.

**Which applet copies a quirk.** Each entry says so itself. `portuale emerge`
keeps Portage's options and their meaning, and copies a quirk unless the entry
says it does not: several are not copied, because copying them would leave the
user worse off (`docs/charter.md`). `portuale mrg` (the Mrg interface) is free
to differ wherever Portage is suspected to be buggy.

Each entry says: what Portage does (with source citation and how it was
observed), the **first Portage version where it was seen**, why it looks wrong,
whether `portuale emerge` / `portuale mrg` copy it, and a status (`suspect` =
looks wrong, not yet confirmed with upstream; `confirmed` = an upstream bug
exists; `by design` = intended but surprising). The first-seen version is the
oldest Portage the behaviour was observed on; when only the current one was
checked, say so (this is not a claim that older versions are free of it).

Add new entries at the end. Do not rewrite old ones; correct them in place only
when a claim turns out false.

## Q1. `emerge -uD` silently skips an update when an installed node is already in the graph (suspect)

- **Observed** (2026-10-22, host `@world`, backlog #484; re-confirmed on the
  repaired binhost cache, see #487):
  `sys-firmware/edk2-bin` 202408 is installed; 202608 is visible and newer. The
  dep `|| ( sys-firmware/edk2 sys-firmware/edk2-bin )` of an installed parent
  resolves to the installed 202408, and no update is offered, and no "skipped
  due to a dependency conflict" notice is printed.
- **Why**: `_wrapped_select_pkg_highest_available_imp` first looks for an
  existing node in the graph (`find_existing_node`, `depgraph.py` ~8190). The
  package tracker's `match(..., installed=False)` still lists installed
  packages that earlier deps added as graph nodes, so an installed node pinned
  earlier by a different parent (here the `qemu` binary's baked
  `~sys-firmware/edk2-bin-202408`) satisfies the later bare atom, and the newer
  version is never considered.
- **Why it looks wrong**: the result depends on the order in which deps are
  walked. Had the bare atom been walked first, Portage would have picked 202608,
  hit a slot conflict with `qemu`'s pin, and printed the missed-update notice.
  The user sees an update vanish silently in one order and a loud warning in the
  other.
- **First seen**: Portage 3.0.82.2 (the only version checked; the
  `find_existing_node` pass is old, so earlier versions very likely behave the
  same).
- **Portuale**: `portuale emerge` copies it (`graph_installed_reuse` in
  `pass_helpers.rs`), because the merge list must match. `portuale mrg`:
  **decided 2026-10-22: diverge** -- always pick the newest visible version,
  independent of walk order (then a slot conflict and the skipped-update
  notice, if any, follow normally). Implementation filed as #489, closed WONTFIX 2026-11-10 (owner dropped the `mrg`-only divergence)
  yet. Fixture: pmtest `f484b-*`.

## Q2. The missed-update notice depends on binhost build timestamps (suspect)

- **Observed** (2026-10-22, host `@world`, backlog #484; re-confirmed on the
  repaired binhost cache, see #487): `app-misc/mime-types`
  has an installed instance (build 2, `USE=nginx`) and a binhost instance
  (build 1, `USE=-nginx`, newer `BUILD_TIME`). `--newuse` makes the first walk
  pick the binhost build; `www-servers/nginx` needs `[nginx]`; the slot conflict
  removes the binary and keeps the installed one. Portage then prints
  "WARNING: One or more updates/rebuilds have been skipped due to a dependency
  conflict" for `mime-types`.
- **Why**: `_get_missed_updates` skips the notice only if the kept package is
  greater than the removed one, and for two built packages of the same version
  `Package.__gt__` compares `BUILD_TIME` (`Package.py` 850-858). The binhost
  build is newer, so the kept installed package counts as "older".
- **Why it looks wrong**: the "skipped update" is the same version and the same
  cpv; it is a rebuild with different USE, and the reported conflict is just
  the USE the user already runs. Had the installed build been newer by
  timestamp, there would be no notice. A timestamp is an accident of when a
  binhost was filled.
- **First seen**: Portage 3.0.82.2 (the only version checked; the `BUILD_TIME`
  tie-break in `Package.__gt__` belongs to the binpkg-multi-instance work, so
  earlier versions without it do not have this behaviour).
- **Portuale**: `portuale emerge` copies it (`installed_twin_is_newer_build` in
  `direct_solve.rs`; the notice names `binary` and the build id). `portuale
  mrg`: **decided 2026-10-22: copy** (same as `emerge`, no divergence).
  Fixture: pmtest `f484-*` (both timestamp orders).

## Q3. The "causing rebuilds" list is in hash order, so two runs can print it differently (suspect)

- **Observed** (2026-10-22, host `@world`, backlog #486 close-out): in
  `The following packages are causing rebuilds:` Portage lists the providers
  and, under each, its rebuilt consumers in an order that is not the merge-list
  order and not alphabetical (for example `libbpf` before `boost` and `xorg-server`
  before `libplasma`; under `boost` the rows run hugin, mdds, mariadb, libcmis, ...).
- **Why**: `_show_abi_rebuild_info` (`depgraph.py`) walks sets and dicts keyed by
  `Package` objects, whose hash comes from the cpv string, so the order most likely
  follows `PYTHONHASHSEED` (random per process; not re-run with a pinned seed).
- **Why it looks wrong**: the same resolution prints a differently ordered block
  on every run; a diff or a log comparison sees noise.
- **First seen**: Portage 3.0.82.2 (the only version checked).
- **Portuale**: `portuale emerge` prints the group in provider and consumer
  alphabetical order, because there is no stable Portage order to copy; compare
  these blocks as sets. `portuale mrg`: same (sorted).

## Q4. The flags of a `Change USE:` cycle suggestion are printed in hash order (suspect)

- **Observed** (2026-10-23, backlog #506, `LLM/evidence/2026-10-23-506/`): for
  `dev-libs/cddseva` (`doc? ( B ) nls? ( B )`, `--autounmask-use=n`) Portage
  3.0.83 printed `(Change USE: -nls -doc)` in the recorded run and
  `-doc -nls` under `PYTHONHASHSEED=0..6`, `-nls -doc` under `PYTHONHASHSEED=7`;
  the twelve-flag `PORTAGE_CIRCULAR_MAX_USE_FLAGS=16` suggestion is a random
  permutation as well.
- **Why**: `circular_dependency_handler._find_suggestions`
  (`lib/_emerge/resolver/circular_dependency.py`) joins the flags of each
  solution, a `frozenset` of `(flag, state)` pairs, without sorting, and string
  hashing is seeded per process.
- **Why it looks wrong**: the same resolution prints a different line from run to
  run; the per-edge `USE=` list added in 3.0.83 (`_edge_description`) is sorted.
- **First seen**: Portage 3.0.83 (the only version checked; the join is older).
- **Portuale**: `portuale emerge` prints the flags sorted; compare the line as a
  set (`compare.sh` in the evidence directory does). `portuale mrg`: same.

## Q5. The `-arch keyword` mask reason can never be printed (suspect)

- **Observed** (2026-10-23, backlog #506): a package with `KEYWORDS="-amd64"` on
  an `amd64` system is reported `(masked by: missing keyword)`, and the circular
  report lists it as a masked alternative that `package.accept_keywords` can
  unmask (`dev-lang/cddgok-bootstrap-1`, shape 42 of
  `LLM/evidence/2026-10-23-506/`).
- **Why**: `_getmaskingstatus` (`lib/portage/package/ebuild/getmaskingstatus.py`)
  has a branch for `gp == "-" + myarch` that would report `-amd64 keyword`
  without an unmask hint, but it walks the keywords from
  `KeywordsManager.getKeywords`, which stacks them incrementally
  (`stack_lists(..., incremental=True)`) and so drops every `-arch` token first.
- **Why it looks wrong**: the dead branch says the author meant `-arch` to be a
  distinct, not config-liftable mask; the user is told a keyword is missing when
  the ebuild explicitly marks the arch broken.
- **First seen**: Portage 3.0.83 (the only version checked).
- **Portuale**: `portuale emerge` copies it (`masked_deps.rs`,
  `candidate_masking_reasons`). `portuale mrg`: same until decided.

## Q6. `--circular-deps-report=json` prints hash-ordered `use_changes` objects and every cycle once per member (suspect)

- **Observed** (2026-10-23, backlog #507, `LLM/evidence/2026-10-23-507/`): for
  `dev-libs/cddseva` the `solutions[0].use_changes[0]` object came out as
  `{"nls": false, "doc": false}` in one run and `{"doc": false, "nls": false}`
  in the next (six runs without `PYTHONHASHSEED`: 2 and 4); the twelve-flag
  `PORTAGE_CIRCULAR_MAX_USE_FLAGS=16` object is a random permutation. Separately,
  a two-package ring is listed twice in `cycles`, once starting at each member
  (`dev-libs/usecyclea` -> `[b, a]` then `[a, b]`; a four-ring four times), and
  `shortest_cycle` is the first of them.
- **Why**: `_show_circular_deps_json` (`lib/_emerge/depgraph.py`) builds each
  `use_changes` entry with `dict(solution)`, where `solution` is a `frozenset`
  of `(flag, state)` pairs (same cause as Q4), and takes `handler.cycles`
  straight from `digraph.get_cycles`, which yields one rotation per node.
  `parent_solutions[pkg]` is a `set` of those frozensets, so the order of the
  `use_changes` list of one package is hash order too.
- **Why it looks wrong**: the report is meant for tinderboxes and other
  consumers ("machine readable form"), and two runs of the same resolution give
  different bytes; the rest of the document is sorted on purpose (`affecting_use`,
  `test_dep_parents`, `search_truncated`, `solutions` by cpv). The rotations are
  the same cycle reported again, so a consumer counting `len(cycles)` counts
  members, not cycles.
- **First seen**: Portage 3.0.83 (the option is new in 3.0.83).
- **Portuale**: `portuale emerge` prints `use_changes` objects with their flags
  sorted and the solutions of one package in sorted order (one of Portage's
  possible outputs), and copies the rotations exactly. `portuale mrg`: same until
  decided. Compare the key order of `use_changes` as a set (`compare.sh` in the
  evidence directory sorts the keys).
- **2026-12-28**: portuale no longer copies the repetition: `cycles` holds each cycle once (`distinct_cycles`).

## Q7. `--depclean ARG` names a cycle as "only required by packages that it requires itself" even when a world-listed member is still needed by @world (suspect)

- **Observed** (2026-10-23, backlog #508, `LLM/evidence/2026-10-23-508/`, shape
  `06-pair-world-parent`): the world file lists `dev-libs/dccycw` and
  `dev-libs/dccyca`, the cycle is `dccyca <-> dccycb`, and `emerge -p --depclean
  dev-libs/dccyca` prints `dev-libs/dccyca-1.0 is only required by packages that
  it requires itself. Pass all of them at once in order to remove them:
  emerge --depclean =dev-libs/dccyca-1.0 =dev-libs/dccycb-1.0`. The suggested
  command, passed with both atoms, selects both packages for removal (`Number to
  remove: 2`), `dccyca` included even though `@world` names it.
- **Why**: `show_cycle_suggestion` (`lib/_emerge/actions.py`, added by
  `96c320967`) skips only the protected set when it looks for parents outside the
  cycle. In `args` mode `_calc_depclean` empties `selected_set` (`deselect`
  defaults to on), so the `world` set is never recorded as a parent of the
  cycle members (`_parent_atoms` of `dccyca` holds just `dccycb`). The
  `@selected` membership therefore never blocks the notice, and the wording
  "only required by packages that it requires itself" is untrue for that package.
- **Why it looks wrong**: the notice exists to explain why a package survives
  `--depclean ARG`; for a package the world file still names, it is not the
  reason. The command it prints removes a world-listed package. This is the
  documented argument semantics (named packages are removed and deselected), so
  the removal itself is consistent; the wording is what looks off. The commit's
  own comment ("Only protected because --depclean was given arguments") shows the
  author considered the parent set, and did not mention world.
- **First seen**: Portage 3.0.83 (`96c320967`, bug 346351).
- **Portuale**: copies it. `pretend/removal/depclean.rs` and
  `portage-repo/src/depclean.rs` (`cycle_suggestions`) print the notice for a
  world-listed member, because portuale drops `@selected` seeds in `args` mode
  like Portage. Pinned by `test_508_world_listed_member_still_gets_the_notice`.

## Q8. `use_reduce` without `token_class` accepts a use dep that `Atom` rejects, and its two error texts differ (suspect)

- **Observed** (2026-10-23, backlog #510, `LLM/evidence/2026-10-23-510/`,
  `probe.py` run with `python3 -I` on the host and on the 3.0.82.2 tag, first
  built by hand and rebuilt with the tag's meson `_parser` target for #529):
  for `cat/pkg[a(+),-a]` in EAPI 8 and in EAPI-less mode,
  `Atom("cat/pkg[a(+),-a]")` raises `Invalid use dep: '-a'`, while
  `use_reduce("cat/pkg[a(+),-a]", eapi="8")` (no `token_class`) returns
  `['cat/pkg[a(+),-a]']`. With `token_class=Atom` **and no `is_valid_flag`**
  the reducer raises `InvalidDependString: invalid use dep token: '-a'` on
  **both** 3.0.82.2 and 3.0.83 (the C fast path, `src/dep_parser.c`
  `py_classify_use_deps`); that text did not change in 3.0.83.
- **The two texts**: `Package._validate_deps` passes `is_valid_flag`, and the
  C fast path requires `is_valid_flag is None`
  (`lib/portage/dep/__init__.py:1079-1086`), so `emerge` takes the Python
  path and prints the wrapper `Invalid atom (%s), token %s` (:974). The
  capture is `LLM/evidence/2026-10-24-531/`: `emerge -p` masks the package
  with `invalid: RDEPEND: Invalid atom (Invalid use dep: '-a'), token 1`,
  identical on the host and on portuale.
- **Why**: `use_reduce` only builds `Atom`s when `token_class` is given
  (`lib/portage/dep/__init__.py`, the fast-path gate `token_class is Atom`, and
  the regex path that calls `token_class`). Without it the tokens are plain
  strings, so the missing-USE-default rule of `_use_dep` is never run. The
  reducer's `Atom` path and the constructor agree on acceptance; only the
  string path is looser.
- **Why it looks wrong**: a dependency string the reducer hands back as valid
  would be rejected by the constructor it is supposed to mirror; callers that
  reduce a string to flags and never build `Atom`s (`use_reduce` default) see
  an atom Portage itself calls invalid.
- **Not reproduced**: the plan (`LLM/02.442-port-portage-3.0.83.opus.md`,
  S10b) said 3.0.82.2 made the two entry points disagree on `games-arcade/2048`,
  `dev-util/timidity--` and `cat/pkg[a(+),-a]`. On the 3.0.82.2 tag, built with
  its own C parser (hand-built and meson-built), all three agree: the C-parser
  fixes it needs (`6a64fb2f4`, `4f76d9ee5`, `a2206fc32`, equal in 3.0.83 to
  `450282d84`, `8bf578fd7`, `bdce305cd`) are already in that tag. The
  disagreement existed only before those commits, not in a released version.
  Erratum: `LLM/02.442-port-portage-3.0.83.errata.md`.
- **First seen**: 3.0.82.2 (the string path and both error texts).
- **Portuale**: copies the string path. `portage-use-reduce`'s `use_reduce_flat`
  takes the plain token list and only the `_validated` variant runs an atom hook
  (`crates/portage-use-reduce/src/lib.rs`).
- **Decision (backlog #526): mimic.** `portuale emerge` and `portuale mrg` both
  reduce dep strings through `portage-repo`'s `validate_dep_string`, which
  always supplies the Atom hook and the valid-flag closure
  (`crates/portage-repo/src/dep_validate.rs`), so the loose string path is
  never the validation path in either applet. It stays loose for the
  flag-only reductions (collisions, licence/fetch restriction, slot
  expansion), where Portage is just as loose and an atom's use-dep defaults
  cannot change the answer.

## Q9. A deprecated profile `virtuals` file is reported through `warnings.warn`, so the interpreter's install path and a source line of Portage's module are printed (suspect)

- **Observed** (2026-10-24, backlog #513, `LLM/evidence/2026-10-24-513/captures/02-profile-nonempty.portage.err`, host 3.0.83): a non-empty profile `virtuals` file prints, on stderr, `/usr/lib/python3.14/site-packages/portage/package/ebuild/_config/VirtualsManager.py:54: UserWarning: <profile>/virtuals is deprecated, support for PROVIDE virtuals was removed in portage-2.3.25, use GLEP 37 virtual packages instead` and then the line `  warnings.warn(`. It is printed once per run for each such file (chain order, parents first, `/etc/portage/profile` last) and for every action that loads the config (`-p`, `-s`, `--info`, `--version`, merges). The user-level `/etc/portage/virtuals` is different: a plain `writemsg` block with no Python frame, printed only by the validating actions (`config.py:1474-1479`).
- **Why it looks wrong**: the frame names the interpreter's install prefix and a line of Portage's own module, which is an implementation detail of the Python warnings machinery and differs by machine. Portage's other deprecation of this kind has the same shape: `KeywordsManager.py:88-92` (`package.keywords`) is also `warnings.warn(... UserWarning)`, so the frame is not specific to `virtuals`. The two user-level notices (`--info` gets the profile frame but not the `/etc/portage/virtuals` block) are also inconsistent with each other.
- **Portuale**: copies the message and the `  warnings.warn(` line, with the location written as `portage/package/ebuild/_config/VirtualsManager.py:54` (no interpreter prefix; the pins stay hermetic). The user block is copied in the validating actions only. Portuale's `package.keywords` notice (`portage-profile/src/resolve/package_masks.rs`, `atom_lines`) carries the same frame shape at `KeywordsManager.py:89` (backlog #547).
- **First seen**: 3.0.83 (commit `3a3a119d8`, `64e2735c3`).
- **2026-12-28**: portuale prints its own `!!! <file> is ignored: ...` line, without the Python warning frame; `package.keywords` likewise.

## Q10. A hard link member breaks the compressed-stream extraction that follows it (suspect)

- **Observed** (2026-10-24, backlog #514, `/tmp/probe514e.py`,
  `/tmp/probe514f.py`, L5 cell `dotdot-hardlink` control output): Portage
  3.0.83 `gpkg.tar_safe_extract.extractall` over a zstd stream (`tarfile`
  `r|` over the decompressor pipe) fails with `StreamError: seeking
  backwards is not allowed` when a data member follows a hard link member.
  Minimized: `image/{r,r/f,l -> r,h -> image/l,x}` extracts rc 0 plain or
  seekable, and rc 0 with no data member after the hard link, but fails
  exactly when the hard link extraction advances the stream past the next
  member's blocks (position 3072 to 4608 in the probe). Through
  `gpkg.decompress` the run reports `!!! Error extracting '<archive>',
  seeking backwards is not allowed`, rc 1, nothing installed.
- **Why it looks wrong**: the archive is valid (plain `tar` and GNU `tar`
  extract it; the uncompressed Portage path extracts it, oracle matrix row
  `c-dotdot-same-depth`), and genuine `image.tar.zst` binpkgs with a
  hardlink-before-data layout would fail the same way. The checks all pass;
  only the extraction half trips, inside CPython's `tarfile` stream
  bookkeeping around link extraction (the 3.14 `makelink_with_filter`
  `realpath` + fallback dance, `tarfile.py` `makelink`, `ExFileObject`
  seek).
- **First seen**: 3.0.83 (container image `localhost/test-portuale`,
  CPython 3.14.8, GNU tar 1.35, host kernel refusing hard-link-to-symlink
  creation, so only Python-written `t=1` members were exercised).
- **Portuale**: does not copy the failure mode (GNU `tar` truncates the
  member under the deferred `..` symlink instead, rc 2), but the composed
  outcome matches: rc 1, nothing installed, empty image dir. The L5 cell
  pins the pair (1, 1) with this quirk cited.

## Q11. The `usage:` block's option order is hash-randomized per process (suspect)

- **What it does**: every argparse-native error (`invalid choice`,
  `unrecognized arguments`) is preceded by the full 78-line `usage:`
  block, whose option order differs from run to run: three identical
  host invocations (`emerge -p --circular-deps-report=none x`) with
  `PYTHONHASHSEED=0/1/42` produce three different md5s, differing from
  the first wrapped line on. Source: argparse builds the usage parts
  from a `frozenset`-ordered option container (the 347-USG cut).
- **Why it looks wrong**: `--help` text is stable, but the error-path
  usage is not -- the same command prints different help in different
  processes.
- **First seen**: 3.0.83 (host Portage, `LLM/evidence/2026-10-23-507/
  captures/53-none.portage.err` vs re-runs).
- **Portuale**: prints the oracle capture's order verbatim on every
  `invalid choice` error (backlog #520), like the sorted `Change USE:`
  flags of Q4 -- deterministic, matching Portage's line set but only
  occasionally its order.

## Q12. `FEATURES=cgroup` resource summaries are measured kernel counters

- **What it does**: under `FEATURES=cgroup`, Portage's `Scheduler`
  constructs a `CgroupManager` (`Scheduler.py:244-252`) and, after each
  build and each install, logs
  `=== Resource usage for {build,install} of {cpv}: {rendered}`
  (`Scheduler.py:427-457`, upstream `55beac58c`); in background mode
  (`-j`) with `-vv` the line is also echoed to the terminal
  (`a6fca880a`, tightened to `-vv` by 3.0.84). A build log path already
  removed with `$T` by the post-merge clean is skipped rather than passed
  to the output function (3.0.84), so background mode never falls back to
  stdout. When the cgroup filesystem is not writable (unprivileged run:
  `Permission denied`, no leaf created), the manager is never kept and
  `_cgroup_finish` returns silently -- no line anywhere, rc 0. Oracle:
  `LLM/evidence/2026-10-23-512/cgroup.sh` (shape 14 as root with both
  lines on stdout; `14-cgroup-degraded` as vivo silent).
- **Why it is not a bug**: the text reports measured kernel counters
  (CPU time, max memory, I/O via cgroupfs); without the accounting there
  is nothing true to print, and Portage's own degraded path prints
  nothing rather than zeros.
- **First seen**: 3.0.83 (only version checked).
- **Portuale**: implemented in the 3.0.84 observability wave (reopening
  backlog #543, originally recorded as a 3.0.83 wontfix; that earlier
  decision is superseded): `portageq/cgroup.rs` carries the cgroup v2
  reader, root detection, controller setup, leaf/stale cleanup, `freeze`
  and the shared `format_resources` helpers; `emerge_build/cgroup.rs`
  runs one per-emerge `CgroupManager` for `FEATURES=cgroup`, places each
  Bash phase spawn in its `(cpv, root)` leaf through `cgroup.procs`,
  reads/freezes the counters at build and install finish, destroys the
  leaf, and emits the summary to the build log and `/var/log/emerge.log`
  (foreground stdout as well, background `-vv` echo through the status
  display, missing `$T` log skipped). It degrades silently when not root
  or when cgroupfs is unavailable/unwritable. The original 3.0.83 root
  and degraded captures above remain the historical proof record.

## Q13. A `categories` line with two names lists neither (grabfile rejoins lines)

- **What it does**: `grabfile` (`util/__init__.py:171-200`) splits each line on whitespace, cuts `#` comments, then rejoins the survivors with single spaces into ONE token per line. A `profiles/categories` line reading `dev-libs dev-python` becomes the single token `"dev-libs dev-python"`, which never matches `dbapi._category_re` (`^\w[-.+\w]*$`) and is dropped — so neither category is listed. One-category-per-line is not just convention; it is load-bearing.
- **Why it looks wrong**: a whitespace-separated list file that silently drops multi-token lines instead of splitting them contradicts every other stacked-list file's reading. portuale's `read_categories_file` splits on whitespace (both names list), which is the lenient reading.
- **First seen**: Portage 3.0.83 (source `3rdparty/portage`, Task 12 S0).
- **Portuale**: copies the file locations, stacking and regex, but not the line-join quirk. A fixture with two categories on one line would diverge (Portage lists neither, portuale both); no shipped file does this.

## Q14. The unlisted-category `!!!` names `etc/portage/categories` for a union set

- **What it does**: `porttree.py:1216-1225` prints `!!! '<cp>' has a category that is not listed in <PORTAGE_CONFIGROOT>etc/portage/categories` even though `settings.categories` is the incremental union of every repo's `profiles/categories` plus that file (`config.py:948-960`). A category missing only from the user file but present in a repo file is listed (no notice); the message still names the user file.
- **Why it looks wrong**: the message points at one member file of a union, sending the reader to edit the wrong file when the omission is in a repo's `profiles/categories`.
- **First seen**: Portage 3.0.83 (source `3rdparty/portage`, Task 12 S0).
- **Portuale**: prints the line verbatim (same path rendering), quirks and all.

## Q15. `int(SIZE)` accepts underscores and newlines (`_get_digests`) (suspect)

- **What it does**: `bintree._get_digests` (`dbapi/bintree.py:2864-2871`) runs the `Packages` `SIZE` through plain `int()`, which accepts surrounding whitespace (including `\n`), a leading `+`/`-`, and single underscores between digits: `int("46_18") == 4618`, `int("4618\n") == 4618` (probed in `LLM/evidence/2026-10-25-review/t4/`).
- **Why it looks wrong**: `SIZE` is written by Portage itself as `str(st.st_size)` (decimal, no adornments), so the leniency only ever fires on hand-edited or hostile indexes; an underscore digit-separator in a size field is never intended input.
- **First seen**: Portage 3.0.83 (source `3rdparty/portage`, Task 4 S0).
- **Portuale**: `parse_index_size` copies the whitespace/sign/digits behaviour but not the underscore quirk (such a `SIZE` is treated as missing: local verifies nothing, remote is refused). Fails closed either way.
- **2026-12-28**: portuale no longer copies the leniency: a `SIZE` that is no number is a damaged record and fails the check of a local package too; without a `SIZE` the digests are still checked.

## Q16. A global-updates SLOT move on a gpkg warns "Package basename mismatched" (suspect)

- **What it does**: `binarydbapi.aux_update` (`dbapi/bintree.py:270-285`) builds `cpv_str = str(cpv)` (the full `dev-libs/slotpkg-1.0`) and passes it to `gpkg(settings, cpv_str, path)` as the basename. The container's own prefix is `slotpkg-1.0`, so `_get_inner_tarinfo` (`gpkg.py:2237-2241`) sees that the prefix does not start with the basename and writes `Package basename mismatched, using slotpkg-1.0` to stderr. It then carries on and rewrites the package correctly.
- **Why it looks wrong**: the basename Portage passes is one it chose itself, not user input. Every gpkg touched by a binary update prints the warning, and the warning points at no actual problem.
- **First seen**: Portage 3.0.83 (source `3rdparty/portage`, plan 02.575 Task 5 capture, `LLM/evidence/2026-10-25-review/t5/stderr.txt`).
- **Portuale**: not copied. The line goes to stderr only and the result is the same. Task 9 (binpkg moves) does not reproduce it.

## Q17. `grab_updates` says "sorted" but returns `scandir` order

- **What it does**: the docstring of `grab_updates` (`lib/portage/update.py:130-162`) promises "a sorted list of tuples", but the function appends files in `os.scandir` order and never sorts them. `_do_global_updates` (`_global_updates.py:89-100`) applies them in that order, so the quarter files (`1Q-2026`, `4Q-2025`, …) are applied in whatever order the filesystem lists them, not by date.
- **Why it looks wrong**: chained moves (A→B in one quarter, B→C in a later one) only resolve if the files are applied oldest first. The docstring shows that this order was intended.
- **First seen**: Portage 3.0.83 (source `3rdparty/portage`, plan 02.575 Task 6 review).
- **Portuale**: not copied. `grab_updates_for_repo` sorts by (year, quarter), which is what the docstring promises. Only a chain that spans several files can tell the two orders apart, and no test fixture has one.

## Q18. `mtimedb["version"]` is write-only (by design)

- **What it does**: `MtimeDB._load` fills a `""` default (`lib/portage/util/mtimedb.py:83-84`) and `__write_to_disk` stamps `str(portage.VERSION)` on every write (`:105`), but nothing in Portage's `lib/` or `bin/` ever reads the key back. `commit` compares the state *before* the version is overwritten (`:94-101`), so the stored value can never trigger a write by itself, and any foreign value is silently replaced on the next real write.
- **Why it looks wrong**: it is not a bug -- just a marker with no reader. It matters because a reimplementation must pick its own value: copying Portage's `3.0.83` would claim a provenance the file does not have.
- **First seen**: Portage 3.0.83 (source `3rdparty/portage`, plan 02.589 Task 2 S0).
- **Portuale**: deliberate difference, not a copy. `portuale emerge` writes `portuale-<crate version>` (today `portuale-300.84.0`); the shape is otherwise Portage's (`t2/a-mtimedb`). `portuale mrg`: same.

## Q19. Interned atoms leak one virtual's `||` choice into its siblings (suspect)

- **What it does**: on the indirect-virtual path, `_select_atoms_highest_available` keeps a virtual's child atoms only when `id(atom)` is in `chosen_atom_ids`, the ids of the atoms `dep_zapdeps` chose in the same parent's disjunctive `dep_check` (`lib/_emerge/depgraph.py:6122-6133`, filter at `:6164-6167`). Since commit `9d109000e` ("dep: intern Atom instances", `lib/portage/dep/__init__.py:100-130`) atoms with one intern key are one object. The key is the text plus the EAPI, repo, USE and unevaluated form (`:1577-1595`). So when one sibling virtual picks `=dev-lang/perl-5.42*`, every other virtual in that call that lists the same atom with the same key gets it as a parent atom too, even when its own `||` picked `=dev-lang/perl-5.44*`.
- **Scope (corrected 2026-11-07, backlog #604)**: the leak is narrower than this entry first said. Only the parent's `||` groups and virtual atoms share the call (`_queue_disjunctive_deps`, `depgraph.py:4872-4904`); its plain atoms never do. The parent's atoms are parsed with its own EAPI, installed or not (`:4367-4374`). A virtual's RDEPEND is parsed with no EAPI when the virtual is installed and with its own EAPI otherwise (`dep/dep_check.py:866-871`). So installed virtuals leak only into each other, and a parent's `||` pick (or a merge-bound sibling) leaks only into a merge-bound virtual of the same EAPI. Probed on Portage 3.0.83 with the `w604*` fixtures (`LLM/evidence/2026-11-06-sweep/604/`).
- **Why it looks wrong**: the identity test was written to tell this virtual's chosen atoms apart from equal atoms elsewhere; interning turns it into an equality test across siblings. On the bed's `dev-perl/XML-Parser` cell (Portage 3.0.83) nine installed perl virtuals that list `=5.44*` first still carry `=5.42*` and show it in the skip block. With interning switched off the same cell ends rc 1, 13/20, and upgrades perl (`LLM/evidence/2026-10-26-575-residues/t9/s0b.md`, `playground/no-intern.py`). Whether a leak happens also depends on the EAPI the atoms were parsed with, which has nothing to do with the dependency.
- **First seen**: Portage 3.0.83, plan 02.589 Task 9 S0b. Not checked against 3.0.82.2.
- **Portuale**: copied by plan 02.589 Task 10b (`sibling_virtual_leaks`, `resolve/rev_dep_or.rs`) and narrowed to the intern key by #604: each atom is keyed by its text and its EAPI (`None` for an installed virtual), the parent contributes only its `||` picks, and a merge-bound virtual takes its leak as extra parent atoms (`merge_bound_virtual_leaks`, recorded in `finish_slot_conflicts`). Not modelled: the repo/USE/unevaluated parts of the key, and a merge-bound virtual under an installed parent.
- **2026-12-28**: portuale no longer copies the leak (`sibling_virtual_leaks`, `merge_bound_virtual_leaks`, about 700 lines). A virtual is a parent of the `||` arm it chose and of nothing else; plans and tries of the pinned shapes did not change, only the packages named as the reason.

## Q20. A slot-conflict handler stop after the first try drops its own suggestion (suspect)

- **What it does**: `need_config_change` returns True for the handler arm only in the call that builds the handler (`lib/_emerge/depgraph.py:11849-11865`). When that happens on a later try, the loop breaks (`:12407-12411`), but `need_display_problems()` (`:11827`, read at `:12420`) is False, so Portage reruns from `get_best_run()` with no masks and backtracking off, and the USE change it found is never shown.
- **Why it looks wrong**: the comment says the handler's changes "are more likely to be useful", yet the run that found them throws them away unless it was try 0.
- **First seen**: Portage 3.0.83, plan 02.589 R4 S0 (`LLM/evidence/2026-10-26-575-residues/r4/captures/pg-late-pass4.txt`).
- **Portuale**: copied by plan 02.589 R4.
- **2026-12-28**: not copied any more: the pass where the change was found is the report, on any try.

## Q21. Asking to turn off a flag that is already off invalidates the candidate (suspect)

- **What it does**: `_force_flag_for_package` (`lib/_emerge/resolver/slot_collision.py:984-1010`) records a "disabled" requirement on a flag the package already has off; `_check_solution` (`:1115-1122`) then treats the candidate as needing a change and Portage suggests a spurious `+flag` on another package.
- **Why it looks wrong**: a requirement already met should not count as a change.
- **First seen**: Portage 3.0.83, plan 02.589 R4 S0 (`r4/captures/pg-force-disabled.txt`).
- **Portuale**: copied by plan 02.589 R4.
- **2026-12-28**: not copied any more: a flag that is already off needs no change, so no spurious `+flag` is suggested; the header follows the number of changes printed.

## Q22. The handler's explanation header counts solutions, its body counts changes (suspect)

- **What it does**: `get_explanation` (`lib/_emerge/resolver/slot_collision.py:728-784`) picks "by applying all of the following changes" or "by applying one of the following solutions" from `len(self.solutions)`, but prints `self.changes`, which `_add_change` (`:205-224`) has already minimised. Several solutions that minimise to one change print "one of the following solutions:" followed by a single change.
- **Why it looks wrong**: the header and the list disagree.
- **First seen**: Portage 3.0.83, upstream `testSlotCollision` case 7 (`r4/handler.md` §8).
- **Portuale**: copied by plan 02.589 R4.

## Q23. A parent the graph rebuilds loses its built slot-operator row from the skip block (suspect)

- **What it does**: when a parent of the withheld update is itself being rebuilt in the same graph, `_slot_operator_check_reverse_dependencies` discards that parent's built slot-operator dependency component before comparing (`lib/_emerge/depgraph.py:2503-2517`; `atom.with_slot("=")`), and the "Record missed updates" tail then records only the stripped `=cat/pkg-ver*` atom for that parent (`:2107-2121`). On the hermetic `dev-libs/p569prov` cell with the tree `p573virt-2` visible, Portage's search rebuilds the installed `p573virt-1`, so the block prints three rows (`p573world` built + menu, `p573virt` menu) instead of four.
- **Why it looks wrong**: the block drops a row for a parent the settled merge list never rebuilds — the rebuild it guards against was backtracked away. The user reads "this consumer does not require the built subslot", which its vdb record says it does.
- **First seen**: Portage 3.0.83, hermetic `#573` cell on host Portage (`LLM/evidence/2026-10-28-573/captures/`): three rows with `p573virt-2` visible, four with `=dev-libs/p573virt-2` masked. The fixture was deleted so the oracle is the clean four-row set.
- **Portuale**: not copied. The built atom rides to the printer as `RevDepPin.built_render` regardless of whether the consumer is rebuilt (plan 02.589 Task 10b keeps the row), so portuale prints both rows for every recorded parent.

## Q24. Independent perl leaves merge in `PYTHONHASHSEED` order (by design)

- **What it does**: `_serialize_tasks` (`lib/_emerge/depgraph.py:9487`) emits the current leaf set in `mygraph.order` via `get_nodes` (`:9569`) / `frontier_leaves` (`:9581`) over `portage/util/digraph.py:213`. That order is the graph's insertion order, built by `_add_pkg`/`digraph.add` (`depgraph.py:3565`), and the walk's atom order comes from set-backed iteration: `_iter_atoms_for_pkg` (`depgraph.py:4988`) iterates `depgraph_sets.atoms.iterAtomsForPackage(pkg)` (`InternalPackageSet`, set-backed), and the yielded `arg_atoms` order drives the `digraph.add(pkg, parent)` calls (`depgraph.py:3789-3793`). For the independent `virtual/perl-*` / `dev-perl/*` leaves of `-puvD @world` this makes the merge order depend on CPython's hash seed.
- **Observed** (2026-10-29, bed `@world`, rows 13-50; capture `LLM/evidence/2026-10-28-601/task3-order-seeds.txt`): `PYTHONHASHSEED=0/2` give Test-Harness, Encode, Math-BigInt; `1` gives Encode, Test-Harness, Math-BigInt; `3/4` give Math-BigInt, Test-Harness, Encode; `5` gives Encode, Math-BigInt, Test-Harness. The capture holds one merge list per seed -- the schedule that run settled on, not every backtracking schedule it tried -- and seed 1's captured schedule itself has Encode before Test-Harness. The bed pins seed 0 precisely so the oracle is reproducible (`differential-test-bed/layers/l0/in-container.sh`). The "causing rebuilds" block's *row order* is the same class of artifact: `_show_abi_rebuild_info` iterates `_forced_rebuilds[root][child]`, a `set` of `Package`s (`depgraph.py:1157`) whose `__hash__` is `Task.__hash__` over a string key (`_emerge/Task.py:24-25`, `Package.py:46`), so the rows come out in hash order; portuale sorts them, which is why the cell's block is set-equal to Portage's, not order-equal.
- **Why it looks wrong**: these packages have no dependency relation to each other, so their relative order is an artifact of set iteration, not of the dependency graph. `sorted()` is used where order matters for cycles, but not for the leaf walk.
- **First seen**: Portage 3.0.83, bed `MULTI_deep-update-world` on 2026-10-29 (plan 02.601 Task 3); not checked against 3.0.82.2.
- **Portuale**: not copied; portuale's order is deterministic. It matches Portage's seed-0 order for the `net-libs/nghttp3` / `sys-libs/libseccomp` pair (after the post-prune bias-key fix, plan 02.601 Task 3). None of the six measured seeds reproduces portuale's full perl-cluster order. Seed 1 is the closest: it agrees with portuale's own rows through #18 (`virtual/acl`, `dev-libs/libpcre2`, `app-arch/unzip`, `dev-lang/perl`, `virtual/perl-Encode`, `virtual/perl-Test-Harness`; portuale's rows are in `LLM/evidence/2026-10-28-601/cell-postfix-captures.txt`) and diverges at #19, Portage `virtual/perl-Math-BigInt` against portuale `virtual/perl-CPAN`. The bed cell's remaining `[order]` row is allowlisted in `differential-test-bed/compare/known-divergences.yaml` (`perl-cluster-hash-order-601`).

## Q25. An installed package's injected libc atom becomes a real dependency once its ebuild leaves the tree (suspect)

- **What Portage does**: `_inject_libc_dep` (`lib/portage/package/ebuild/doebuild.py:3060`, bug #753500) appends a bare `>=<libc-provider>-<version>` to the `RDEPEND` recorded in every built package. While the ebuild is in the tree, dynamic deps read the ebuild and the atom is never seen. When the ebuild is removed from the tree but the package stays installed, the vdb string is walked and the atom is an ordinary `runtime` edge to glibc.
- **Why it looks wrong**: the atom was added to record the build's libc, not to order merges, yet it changes the merge order of unrelated dependents (`net-libs/ngtcp2` after `sys-apps/lsb-release` in `dev-lang/rust`) only because a tree sync removed an old ebuild.
- **First seen**: Portage 3.0.83, bed `dev-lang_rust` after the 2026-10-29 repo update (`dev-libs/openssl-3.5.7` dropped from the tree).
- **Portuale**: copied (#624); the strip applies only while the ebuild exists.


## Q26. New-style virtuals ship `!>` blockers unparseable by Portage's own grammar (suspect)

- **What Portage does**: `virtual/perl-Scalar-List-Utils-1.630.0-r1` and
  `virtual/perl-Encode-3.210.0-r2` (bed tree @ `e07309ba6`) carry
  `!>perl-core/<name>-${PV}-r999` with the revision-bearing `${PV}` expanded,
  i.e. `!>perl-core/Scalar-List-Utils-1.630.0-r1-r999` and
  `!>perl-core/Encode-3.210.0-r2-r999` — two `-rN` suffixes. Portage's own
  `Atom()` rejects both (`InvalidAtom`; `use_reduce(..., token_class=Atom)`
  raises `InvalidDependString: Invalid atom (...), token 9`, checked on
  3.0.83). Production never evaluates them: the depgraph catches
  `InvalidDependString` and skips the parent's atoms (`depgraph.py:2648`,
  `:3233`, `:3687`, `:3769`, `:3961`, `:4375`, `:4392`, `:4403`), so the
  blockers are silently dead — the cells resolve with the `||` arms alone
  (S0 #645: `Sub-Name-0.280.0-r1` / `perl-core/Encode-3.210.0` merge, no
  blocker rows). The S0 probe hand-expanded `${PV}` without the revision
  (`!>...-1.630.0-r999`, `!>...-3.210.0-r999`), which is why the playground
  oracles never see the invalid form.
- **Why it looks wrong**: the tree text is not parseable by the package
  manager's own atom grammar; the `!>` guard the ebuild claims to install is
  void. Repoman should flag `${PV}-r999` on a revisioned `${PV}`.
- **First seen**: Portage 3.0.83 (the only version checked), bed tree
  `e07309ba6`, noticed 2026-11-03 while building the #647 fixture family:
  portuale's unparsed-token invariant (`test_output_invariants.py` §4)
  flagged `!>dev-libs/p647enccore-3.210.0-r2-r999` at the `blockers` and
  `installed_meta` sites, and the debug build named the exact token.
- **Portuale**: `portuale emerge` copies the *effect* (the atoms are dropped,
  exactly as production skips them), not the text: the #647 fixtures carry
  the probe's valid forms (`!>...-1.630.0-r999`, `!>...-3.210.0-r999`) so the
  §4 invariant stays at zero dropped tokens. `portuale mrg`: no decision.

## Q27. `display_problems` passes the `_pkg_use_enabled` method, not its result, as `use=` (harmless)

- **What it does**: the "installed packages are masked" loop calls `get_masking_status(pkg, pkgsettings, root_config, use=self._pkg_use_enabled)` (`lib/_emerge/depgraph.py:11418-11420`) -- the bound method, where `_get_masked_packages` passes `modified_use = _pkg_use_enabled(pkg)` (`:12621-12626`).
- **Why it looked wrong**: `use` reads as "this package's USE", and a method object is not one.
- **Checked 2026-11-07 (Portage 3.0.83)**: inert. `get_masking_status` only forwards `use` to `_get_masking_status` (`:12718-12724`), whose body never reads it (`:12727-12746`, `_getmaskingstatus` is called without it). Whatever is passed, the reasons are the same. Found as an unconfirmed candidate in the 2026-11-06 sweep (`LLM/evidence/2026-11-06-sweep/clusterC.md`).
- **Portuale**: nothing to copy; `candidate_masking_reasons` takes no USE argument either.

## Q28. A slot holding two nodes keeps the installed one for a later edge (observation only)

- **What it does**: in the bed debug log `differential-test-bed/logs/tmp-601-order-debug/real.txt:6715-6735` Portage first selects `perl-5.44.0` for `sys-kernel/linux-headers`'s optional perl dependency, then logs "Re-used Child: perl-5.42.2". The reuse comes out of `_check_slot_conflict` (`lib/_emerge/depgraph.py:3676-3690`), which takes the first candidate of `package_tracker.match`, sorted ascending (`package_tracker.py:254-255`). Backlog #617.
- **Status**: observation from the log, not a confirmed quirk. It is not known whether Portage does this on purpose, and it could not be reproduced on this host. No output differs: both merge lists agree and the `PARENTS`/`BIAS` sets agree on the cell.
- **Portuale**: not copied, and no code touched. The owner (2026-11-07) thinks keeping `5.44.0` in the edge is the right behaviour. No bug in the imported bug list (`portage_bug_list_2026-11-07.html`) matches.

## Q29. `@changed-deps` is always empty: `ChangedDepsSet.load` compares the return values of `strip_slots`, which returns `None`

- **What it does**: `ChangedDepsSet.load` (`lib/portage/_sets/dbapi.py:599-650`) builds `vdbvars` and `pdbvars` as `[strip_slots(use_reduce(...)) for k in depvars]`. `strip_slots` (`lib/portage/dep/_slot_operator.py:11-21`) edits its argument in place and returns `None`, so both lists are `[None, None]` and `vdbvars != pdbvars` is never true.
- **Observed 2026-11-08 (Portage 3.0.83)**: on this host `load_default_config(...).getSets()["changed-deps"].getAtoms()` is empty, while five installed packages (`dev-lang/perl-5.44.0`, `net-fs/samba-4.25.0`, `media-libs/opencv-4.14.0`, `dev-python/setuptools-rust-1.13.0`, `sci-geosciences/routino-3.4.3`) have run-time dependency strings that differ from their ebuilds'; `emerge --changed-deps` (`depgraph.py`, `_changed_deps`) does find changed dependencies and is not affected.
- **Why it looks wrong**: the set's description promises the packages whose vdb `*DEPEND` entries are outdated; it can never name one. First seen: 3.0.83 (only this version was checked).
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied. The experiment `experiment-pre-sort-atoms` (retired 2026-11-12, backlog #684; the function stayed in `portage-repo`) built the set the class means to build, through `portage_repo::installed_deps_changed` (the `--changed-deps` comparison, run-time keys only); it therefore differed from Portage's output by design.

## Q30. `-puD @world` exits 1 when a held-back-able update needs a USE change for an installed consumer

- **What it does**: with installed `dev-libs/w605x-1` built with `w605flag` and a world consumer whose `RDEPEND` is `dev-libs/w605x[w605flag]`, Portage keeps `U w605x-2` (flag off) in the `-puD @world` plan, then reports the USE change `>=dev-libs/w605x-2 w605flag` and returns rc 1 (`_complete_graph`, `depgraph.py:8807-8834`).
- **Observed 2026-11-10 (Portage 3.0.83)**: same root, `emerge -puD @world` prints the five merge rows including `U w605x-2`, then "The following USE changes are necessary to proceed", rc 1.
- **Why it looks wrong**: the update is optional and the installed state is healthy; staying on `w605x-1` satisfies every dependency. Refusing the whole plan for it makes a routine `-uD` fail.
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied. It leaves `w605x` at 1 and exits 0; the missing hold-back note is backlog #699 (was #673).


## Q31. A provider upgrade is skipped even when every installed package that pins the old version could follow it

- **What it does**: with `dev-lang/perl-5.42.2` installed and `5.44.0` visible, `emerge -pv dev-lang/perl` plans `[ebuild R] dev-lang/perl-5.42.2` and prints "One or more updates/rebuilds have been skipped due to a dependency conflict", naming 48 installed packages (`virtual/perl-*` with `=dev-lang/perl-5.42*`, `dev-perl/*` with `dev-lang/perl:0/5.42=`). The conflict handler masks `5.44.0` and stops there (`_slot_confict_backtrack`, `depgraph.py`; the missed-update block is `_show_missed_update`).
- **Observed 2026-11-10 (Portage 3.0.83, bed `l0-20261110T162505Z` and later)**: all 69 pins have a way to 5.44. The 26 `dev-perl/*` plus `app-text/po4a` bind `dev-lang/perl:0/5.42=`, so a rebuild rebinds them. 12 `virtual/perl-*` already accept 5.44 in today's ebuild (a same-version reinstall mends them). 17 need a newer version that the tree already has (`virtual/perl-CPAN-Meta-2.150.13`, `-IO-1.560.0`, `-Encode-3.240.0`, ...). Read off the md5-cache of the `gentoo` tree at commit `61107b97` (a one-off script, not kept); not checked with Portage's own resolver.
- **Why it looks wrong**: nothing needs to stay at 5.42; the system could be brought to 5.44 consistently. Portage's backtracker only masks the new version and never tries to move the holders with it, so a routine update is withheld for good.
- **Status**: suspect, not reported upstream. Only the bare request was observed; the `-uD @world` form was not compared.
- **Portuale**: not copied (backlog #698). Holders that can follow are planned with the provider; a holder with no route (or a USE-dependency pin) still withholds the update, with the same skipped-update block. Portage's `R` + skip stays the hint for the withheld case. Under `--backtrack=0` the old behaviour is kept (no second walk).

## Q32. The libc package gets a dependency on itself because `_inject_libc_dep` calls `pkgcmp` with strings

- **What Portage does**: `_inject_libc_dep` (`lib/portage/package/ebuild/doebuild.py:3060`, bug #753500) skips the injection for the libc package itself: `if pkgcmp(mysettings.mycpv, libc_realized_atom) is not None: ... break` (`:3069`). `pkgcmp` (`lib/portage/versions.py:261`) takes two `pkgsplit` tuples and returns `None` when `pkg1[0] != pkg2[0]`. The call passes two cpv strings, so `pkg1[0]` is the first character and the rest is joined character by character; the result is `None` for every pair and the guard never fires.
- **Observed** (2026-11-28, Portage 3.0.83, bed `l3-smoke`, capture `differential-test-bed/logs/l3-20261128T022053Z`): the ebuild's `RDEPEND` ends at `>=net-dns/libidn2-2.3.0`, yet the vdb entry of `sys-libs/glibc-2.43-r4` holds `... >=net-dns/libidn2-2.3.0 >=sys-libs/glibc-2.43-r2` (the installed libc at build time). `pkgcmp('sys-libs/glibc-2.43-r4', 'sys-libs/glibc-2.43-r2')` returns `None` when run by hand.
- **Why it looks wrong**: the code comment says "We don't want to inject deps on ourselves (libc)". The recorded atom is satisfied by the package itself and carries a stale build-host version.
- **First seen**: Portage 3.0.83, bed L3 on 2026-11-28; not checked against 3.0.82.2.
- **Portuale**: not copied; `inject_libc_dep` (`crates/portuale/src/ebuild_phases/post_install_meta.rs`) returns early for a libc provider, as the comment intends. The L3 cell allowlists the difference as `l3-glibc-self-libc-dep` in `differential-test-bed/compare/known-divergences.yaml`. Related: Q25.

## Q33. A plain request for the newest puller is planned on the old puller and a skipped binding instead of moving the provider

- **What it does**: with `p589bprov-5.42` and a virtual `p589bvirt-1` installed (`|| ( =p589bprov-5.42* ~p589bcore-1.0 )` plus `p589bprov:=`), and two visible pullers (`p589bpull-1` needs `=p589bprov-5.42*`, `p589bpull-2` needs `=p589bprov-5.44*`), `emerge dev-libs/p589bpull` (no `--update`) backtracks 4/20, plans `N p589bpull-1` and prints a skip WARNING for `p589bprov:0/5.42=`.
- **Observed 2026-11-28 (Portage 3.0.83)**: pmtest `test_580_t2_built_atom_conflicts_with_the_update`, archived capture `t10b/captures/t2-plain-portage.txt`.
- **Why it may be improvable (a suggestion, not a confirmed bug)**: the installed virtual can follow the provider through its `||` arm, so a plan with `U p589bprov-5.44`, `N p589bcore-1.0`, `rR p589bvirt-1`, `N p589bpull-2` satisfies everything: newest puller, repaired binding, nothing skipped. Portage ends on an older puller and a warning although a clean plan exists. Worth suggesting to the Portage developers.
- **Status**: not reported upstream; owner chose to record it as a hint (2026-11-28).
- **Portuale**: not copied (#833, owner decision "reading A"): the plan moves the provider because the newest requested puller needs it (charter properties 1 and 3).

## Q34. `ebuild <file> depend` ends in a Python TypeError

- **What it does**: `bin/ebuild` lists `depend` among its commands (the `--help` text names it), but `doebuild` raises on it: `raise TypeError("returnproc or returnpid must be True for depend phase")` (`lib/portage/package/ebuild/doebuild.py`, the `depend` branch near line 1136), and `bin/ebuild` calls `doebuild` without `returnproc`/`returnpid`.
- **Observed 2026-12-02 (Portage 3.0.83, host)**: `PORTAGE_CONFIGROOT=<fixtures> ROOT=<fixtures> ebuild --skip-manifest fixtures/repo/dev-libs/p863fetch/p863fetch-1.0.ebuild depend` prints a traceback ending `TypeError: returnproc or returnpid must be True for depend phase`. Without `--skip-manifest` it stops earlier at `Missing digest for ...`.
- **Why it looks wrong**: a documented command can never work; the user gets a traceback instead of a message.
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied. `ebuild <file> depend` is refused by name with a message that says the command is not supported and what to use instead (plan 02.863, S7; `crates/portuale/src/ebuild_cli.rs`).

## Q35. The tree Manifest check is strict-only, MISC-blind, and exempts only `digest`/`manifest`/`help` (by design, portuale diverges)

- **What it does**: `doebuild`'s tree pre-check (`lib/portage/package/ebuild/doebuild.py:999-1040`) runs only with `FEATURES=strict` on a thick porttree, and only for commands other than `digest`/`manifest`/`help`. Without strict, an unlisted EBUILD or AUX file is a `digestcheck.py` warning (`!!! A file is not listed in the Manifest: ...`, rc 0); a `metadata.xml` with no `MISC` entry passes silently even under strict, because only `files/` is ever walked (`digestcheck.py:137-167`); a missing package Manifest is never noticed without strict (the whole gate needs `"strict" in features), and under strict it is `eerror("Manifest not found for ...")`, rc 1 (`:1021-1028`). `clean`, `qmerge` and `unmerge` are not exempt: under strict their tree is checked like any other command's.
- **Observed** (2026-12-01/02, Portage 3.0.83): the S0 matrix (`LLM/evidence/02.947/README.md`) — strict noMISC rc 0 with no complaint, strict noEBUILD/noAUX rc 1, non-strict noEBUILD/noAUX rc 0 with the same text as warnings; the missing-Manifest strict branch read from source (an ad-hoc host probe printed the notice but its rc was confounded by scratch config, so the source line above is the citation).
- **Why it looks wrong**: GLEP 74 rule 3 ("present but not listed fails", `glep-0074.rst:208-233`) and its `:314-318` (`MISC` is `DATA`; the non-strict leniency is deprecated) ask for exactly what Portage does not do. The owner decision (backlog #947, 2026-12-02) is "GLEP 74 always": portuale checks every thick tree file on every route that reads the package directory, with no strict opt-out.
- **First seen**: Portage 3.0.83 (S0; only this version checked).
- **Portuale**: deliberately different, all four facets pinned by #947 S1/S2. An unlisted `metadata.xml` fails (`unlisted_misc_file_fails`); without strict an unlisted EBUILD/AUX still fails (`strict_off_still_checks`); a missing Manifest fails with the fix named (`ebuild <file> manifest`, or `thin-manifests = true`; `thick_directory_without_a_manifest_fails`); `clean` (reads no tree file), `qmerge` (the image is already built) and `unmerge` (installed package) skip the check (`clean_and_help_skip_the_check`, `route_needs_tree_check`). The failure text is portuale's own (charter property 5: messages name the file, the rule and the Manifest).

## Q36. Equal-specificity `package.use` atoms make the first file line win, not the last

- **What it does**: `ordered_by_atom_specificity` (`lib/portage/package/ebuild/_config/helper.py:14-48`) takes the matching atoms in dict order, repeatedly takes `best_match_to_list` (which keeps the first equal match), appends, and then reverses the result before `getPUSE` (`_config/UseManager.py:563-579`) flattens it. For two atoms of equal specificity, the first line of the file therefore overrides the later one.
- **Observed 2026-12-03 (Portage 3.0.83, host)**: a scratch copy of the pmtest fixture tree with `dev-libs/foo` versions 1.0/1.5/2.0 (`IUSE="bar"`) and `package.use` lines `>=dev-libs/foo-1 bar` then `<dev-libs/foo-2 -bar` gives `emerge -pv '=dev-libs/foo-1.5'` → `USE="bar"`. Swapping the two lines gives `USE="-bar"`. The full argv, env and both outputs are in `LLM/evidence/02.959/t6-probe.txt`.
- **Why it looks wrong**: `portage(5)` (`man 5 portage`, the `package.use` section) says "if you need to remove earlier assignments or defaults, you need to explicitly specify '-*'", i.e. the lines are applied in order and a later line overrides an earlier one. The Devmanual has no statement on user `package.use` line order. The reversal makes the first conflicting line win instead.
- **First seen**: Portage 3.0.83 (only this version checked).
- **Status**: confirmed against the man page; not reported upstream.
- **Portuale**: not copied. `user_package_use_tokens` (`crates/portage-repo/src/use_flags.rs`) sorts by atom specificity with a stable sort, so equal-specificity atoms keep file order and the last line wins, as the man page describes. Backlog #959 CLOSED on the owner decision of 2026-12-03; no code change.

## Q37. `emirrordist --tries 0` is documented as unlimited but skips every mirror (suspect)

- **What it does**: `--tries` help says "maximum number of tries per file, 0
  means unlimited (default is 10)" (`lib/portage/_emirrordist/main.py:61-64`),
  but `FetchTask._next_uri` (`lib/portage/_emirrordist/FetchTask.py:274-296`)
  enters only when `remaining_tries > 0 or primaryuri_stack`, with
  `remaining_tries = tries - len(tried_uris)`. At `tries = 0` the gate is
  therefore true only while a primary URI is left, and the half-budget branch
  `remaining_tries <= tries // 2` is already taken, so the primaries are popped
  and no `mirror://` iterator is ever advanced. An SRC_URI with only `mirror://`
  entries ends "no fetchable uris".
- **Observed** (2026-12-05, Portage 3.0.83, host): on a scratch repository with
  `SRC_URI="http://127.0.0.1:9/p1/f.tar mirror://g1/f.tar http://127.0.0.1:9/p2/f.tar mirror://g2/f.tar"`
  and one mirror in each of `g1`/`g2`, `--tries 0` attempted `p1`, `p2` only;
  `--tries 1` and `--tries 2` attempted `g1`, `p1`, `p2`, and `--tries 3`
  attempted `g1`, `g2`, `p1`, `p2`. Capture:
  `LLM/evidence/09.968/t5-tries.txt`.
- **Why it looks wrong**: the option's own help promises unlimited tries, yet a
  mirror-only distfile is reported as "no fetchable uris" although every mirror
  is available and the same file is fetched with `--tries 1`.
- **First seen**: Portage 3.0.83 (only this version checked).
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied. `--tries 0` is unlimited: `next_uri` treats it as an
  effectively infinite budget, so every mirror group and then the primaries are
  tried. Pinned by `next_uri_tries_zero_is_unlimited` and the `tries=0` row of
  `tries_limit_stops_the_loop`.

## Q38. `emerge -uD @world` leaves an installed dependency whose REQUIRED_USE it cannot meet, and finishes (suspect)

- **What it does**: `virtual/wine-0-r11` is rebuilt with `ABI_X86="32* 64"`
  and depends on `app-emulation/wine-staging[abi_x86_32?,abi_x86_64?]`. The
  installed `wine-staging-11.23` has `ABI_X86="64 -32"`, and its REQUIRED_USE
  `wow64? ( !arm64? ( !abi_x86_32 ) )` forbids `abi_x86_32` with `wow64`.
  Portage does not report the unmet dependency: it plans only the virtual
  (`[ebuild   R    ] virtual/wine-0-r11 ABI_X86="32* 64"`, backtrack 1/20), keeps
  `wine-staging` and `wine-proton` as installed, and the run ends with rc 0.
- **Observed** (2026-12-16, Portage 3.0.83, host `seed-desk`, fs-test run
  `/Portuale/2026-12-16T15:02:27-00:00`): Portage `portage.plan.rc` 0 and
  127 packages merged; the end state has `virtual/wine[abi_x86_32]` over a
  `wine-staging` without it. Portuale on the same input stops in 3 s with
  `!!! The ebuild selected to satisfy "app-emulation/wine-staging[abi_x86_32?,abi_x86_64?]" has unmet requirements`
  (`portuale.plan.emerge.log`). The real cause was a missing
  `virtual/wine -abi_x86_32` in the host's `package.use`.
- **Why it looks wrong**: the installed tree ends with a dependency that is not
  met, and nothing tells the user. The virtual has no files, so the harm is
  small here, but the same path would hide a real library.
- **First seen**: Portage 3.0.83 (only this version checked). The exact reason
  Portage drops the `wine-staging` rebuild was not traced (needs `--debug`).
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied, by owner decision (2026-12-16): refusing the plan
  and naming the unmet `REQUIRED_USE` is the correct behaviour, even when the
  package that triggers it is an empty virtual.

## Q39. A same-version reinstall deletes `.pyc` files that the new `CONTENTS` lists (suspect)

- **What it does**: after reinstalling `dev-libs/gobject-introspection-1.86.0-r2`,
  31 of the 84 `giscanner/__pycache__/*.pyc` files are gone from disk, while the
  new vdb `CONTENTS` lists all of them.
- **Observed** (2026-12-22, seed-desk, fs-test run
  `/Portuale/2026-12-22T02:00:04-00:00`): `portage.diff.filtered` shows them as
  `-` only; `state-portage` `CONTENTS` names them. Portuale keeps all 84.
- **Why it looks wrong**: the installed package no longer matches its own record.
- **First seen**: the Portage version of that run; the cause was not traced.
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied.

## Q40. `--cycle-break` builds the temporary package without a dependency that turning a flag off adds (suspect)

- **What it does**: `_cycle_break_candidates` (`_emerge/depgraph.py`) calls
  `_adds_deps` only when the solution enables a flag
  (`any(state for _flag, state in solution)`), while `_apply_cycle_break` only
  drops children. A flag turned off can add a dependency (`!flag? ( dep )`) or
  change a USE dependency (`dep[flag=]`, `dep[!flag?]`); the temporary build
  then runs without it.
- **Observed**: in Portage 3.0.84 by reading the source above; the report came
  from another session against Portage. The same logic in portuale planned
  `ft(-harfbuzz, temporary), hb, ft` for `harfbuzz? ( hb ) !harfbuzz? ( gnutls )`
  with `gnutls` missing (2026-12-23). Portage itself was not run here.
- **Why it looks wrong**: the temporary package is built with a `DEPEND` that
  is not met.
- **First seen**: Portage 3.0.84, the version that added `--cycle-break` (only
  this version checked).
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied by `emerge` or `mrg`. A candidate that adds a
  requirement is not used, whichever way its flags turn; an atom that only loses
  a USE dependency (`dep[flag?]`) is not counted as added.


## Q41. `--usepkgonly=n` still leaves the ebuilds out (suspect)

- **What it does**: `_load_vdb` and the dbs list in `_emerge/depgraph.py:809`
  test `"--usepkgonly" not in myopts`. `--usepkgonly=n` stores `False` under
  the key, so the test fails and the ebuild database is not used, although
  binaries are not exclusive either.
- **Observed**: Portage 3.0.82.2, `-pv --usepkgonly=n <new package>` is rc 1
  `there are no ebuilds to satisfy` (`LLM/evidence/2026-10-18-s8/out/c396-*.txt`).
- **Why it looks wrong**: `=n` is the way to turn off `--usepkgonly` set in
  `EMERGE_DEFAULT_OPTS`, and it leaves the user with no candidate at all.
- **First seen**: 3.0.82.2 (only this version checked).
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied by `emerge` or `mrg`: `--usepkgonly=n` is the same
  as not giving the option.

## Q42. `--resume` takes another build when the saved binary is gone (suspect)

- **What it does**: `_loadResumeCommand` (`_emerge/depgraph.py`, around
  12575-12590) loops over the matches and `continue`s past those that are not
  the saved build. When none matches, the loop variable still holds the last
  rejected candidate, so `if pkg is None` does not fire and that candidate is
  merged.
- **Observed**: by reading the source (3.0.84). Portage was not run here.
- **Why it looks wrong**: the user resumes one build and another is installed,
  without a word.
- **First seen**: 3.0.84 (only this version checked).
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied. The row is dropped with a message.

## Q43. `package.provided` for a new-style virtual is ignored while the tree has a version of it (suspect)

- **What it does**: `_expand_new_virtuals` (`portage/dep/dep_check.py`)
  replaces `virtual/x` with `=virtual/x-<tree version>` before `package.provided`
  is consulted, and looks at the provided list for the virtual's name only when
  there is no tree candidate (`if not a and mychoices`). A provided
  `virtual/x-999` does not match the exact-version atom.
- **Observed**: Portage 3.0.83-r2, `emerge -p -uDN --with-bdeps=y @world` with
  `virtual/linux-sources-999` and `sys-kernel/gentoo-sources-6.1.999` in
  `/etc/portage/profile/package.provided`: `virtual/linux-sources-3-r8` is
  listed as new, for the installed `app-admin/ryzen_smu` `DEPEND`
  (`/Portuale/2026-12-30T18:00:04-00:00/seed-metal/portage.plan.emerge.log`).
- **Why it looks wrong**: the user declared the virtual as provided.
- **First seen**: 3.0.83-r2 (run only there; the code is the same shape in the
  vendored `3rdparty/portage`).
- **Status**: suspect, not reported upstream.
- **Portuale**: not copied. The provided virtual satisfies the atom.
