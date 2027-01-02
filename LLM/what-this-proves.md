# What this proves

> Append-only record of what each slice shipped, with a runnable example.
> New slices append at the end; an entry is never rewritten, and a claim that
> later went stale is corrected by a later entry.
>
> Everything up to 2026-11-07 (21 068 lines, written while Portage was still
> treated as the oracle) is archived, not deleted: see
> [`ARCHIVE.md`](ARCHIVE.md), `what-this-proves.until-2026-11-07.md`. Read
> `docs/charter.md` first: where the archived text says "mimic Portage" or
> "drop-in", the charter wins. `git log` is the same history per commit.

---

Backlog #680 (2026-11-07): a build-time dependency is now merged *usable*
(charter property 2, PMS 8.1). An installed package whose recorded
`:SLOT/SUB=` binding the plan breaks no longer satisfies a dependency in the
merge-order graph, and every build waits for the run-time dependencies of its
build-time dependencies that no installed package satisfies. With the
hand-built `p680*` shape (installed `p680perl-1.0:0/1.0`, XS module `p680xs`
bound to it, `p680doc` DEPENDing on the module, `p680build` BDEPENDing on the
installed tool `p680tool` whose RDEPEND is the module),
`emerge -pvuD app-misc/p680meta` now merges `p680perl`, `p680cycb`,
`p680cyca`, `p680gettext`, `p680xs`, `p680doc`, `p680build`, `p680meta`
(before: `p680build` and `p680doc` at #2-#3, `p680xs` last). Live check, from
the pmtest root: `python3 -m pytest pytests-contract-suite -q -k test_680`.
On the bed, `l0-health-20261107T210124Z` against `l0-health-20261107T195447Z`:
the six plans with the `Locale-gettext` findings (`-puvDN @world`, its
`--exclude sys-devel/gcc` form, `-pve @world`, `-pve @system`,
`-pve app-misc/tmux`, `MULTI_emptytree-system`) are clean, the other 179 have
the same findings. L0 `l0-20261107T205456Z`: 91 clean, 44 unexplained (was 43):
`MULTI_deep-update-world` and `MULTI_emptytree-system` still diverge from
Portage at the same position (#21, #144) inside the perl-virtual cluster, but
portuale now puts `virtual/perl-CPAN` there, so the first no longer matches the
`perl-cluster-hash-order-601` allowlist entry.

**#669: a downgrade picked through an argument's own dependency is `UD`, not `N`.**
When a slot conflict is settled by keeping a version that will be merged, the
slot may already hold a different version. That keeper was always recorded as
`New`, so the row read `N` and `--json` said `new` for an occupied slot. It is
now compared with what the slot holds (Portage `_get_installed_best`): older is
`Downgrade` (`UD`), otherwise `Upgrade`, and `New` only for an empty slot.
Runnable (grounded in Portage 3.0.83's own capture, not copied from its code):
with `w603lib-3` and `w603cons-1` (`RDEPEND="<dev-libs/w603lib-2"`) installed,
`emerge -p dev-libs/w603lib app-misc/w603cons` prints
`[ebuild     UD ] dev-libs/w603lib-1 [3]`, then `R w603cons-1` and the skip
block. Pin: `python3 -m pytest pytests-contract-suite -q -k test_669` in pmtest
(fails with `[ebuild  N     ]` before the change).

**#682: the merge-order candidate sort has a total order, so `emerge` no longer panics or varies between runs.**
Among the mergeable nodes of one `cp`, an entry with no visible candidate
(version `""`) compared equal to every real version, so the sort comparator was
not a total order and the standard sort could panic ("user-provided comparison
function does not correctly implement a total order") depending on the hash
order of its input. A missing or unparseable version now sorts first, the
graph index breaks remaining ties, and the same helper replaces the two other
copies of the pattern. Runnable: `for i in $(seq 30); do portuale emerge -pvuDN
--getbinpkg=n media-video/ffmpeg 2>&1 | md5sum; done | sort | uniq -c` prints
one line with count 30 (before the change 7 runs in 10 aborted with rc 134).
Pins: `version_order_is_total_with_missing_and_unparseable_versions` and
`find_smallest_cycle_ignores_input_order_with_a_versionless_entry` in
`crates/portage-repo/src/merge_order/tests/cycles.rs`. Bed L0
`l0-20261108T110937Z`: 91 clean, identical to the run before the change. The
command still exits 1 on a real resolver result, filed as #685.

**#683: a `||` choice under `--update` now prefers the alternative that holds the upgrade instead of always keeping the installed slot (Portage `dep_check.py:771-775`).** `promote_tied_alternative` (`crates/portage-repo/src/resolve/or_preference.rs`) ports the installed-slots promotion guard with a lazily computed per-choice `want_update`, so `dev-lang/python-3.15.2_p1` and `dev-lang/rust-bin-1.99.0` are added beside (not instead of) the still-needed installed slot. Runnable (live-verified 2026-11-09 on branch `backlog/683-or-upgrade-preference`): `cargo test --release -p portage-repo promote_tied_alternative` prints `19 passed; 0 failed`. Pins: 7 gate legs in `tests_162.rs`. Tester fresh pre-merge: full workspace 3360 passed / 0 failed, fmt clean, clippy 0 warnings. Not verified: the host `-uDNt --getbinpkg=n -p @world` diff and L0 were NOT RUN (owner step).

**#685 (2026-11-08): an installed consumer's pin constrains only its own slot.** `portuale emerge -pvuDN --getbinpkg=n media-video/ffmpeg` used to abort (rc 1, `no ebuilds to satisfy "~llvm-core/llvm-22.1.8[llvm_targets_XCore=]"`) because the pin `~llvm-core/llvm-23.1.4` of the installed lld/lldb/clang-23.1.4 was filed against every slot of llvm. Now it exits 0 with the same plan lines on every run: `for i in 1 2 3; do portuale emerge -pvuDN --getbinpkg=n media-video/ffmpeg | grep -E '^\[|^Total' | md5sum; done` prints one hash three times. Unit tests: `slot_scoped_positive_constraint_spares_other_slots`, `enforced_pin_is_filed_under_the_broken_slot`.

Backlog #687 (2026-11-08): the system a real merge leaves is now checked
against charter properties 1 and 4. `python3
../pmtest/pytests-contract-suite/health_checker.py --installed /` reads the
VDB and the files under a root as a plan that merges nothing and reports an
unmatched runtime or post-merge dependency, a violated blocker or
`REQUIRED_USE`, two packages in one slot, and an installed ELF file whose needed
library the dynamic linker does not find. On this host's real root (2376
packages) it prints no failure in about 30 s and 24 `private-library` notes
(libraries a JDK, systemd or a vendored application keeps outside the search
path). With `--baseline BEFORE.jsonl`, the output of the same run before a
merge, only what the merge introduced fails. The L1 bed runs it in each
consumer container and `compare/health-state-report.py` adds the verdict to
`l1-report.txt`: the glibc + bash gate (`l1-merge-gate.txt`, build, then
`L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1`) gave rc 0 twice, merged 2 of 2, 0 hard
findings and `health of the installed state: 0 failure(s) introduced by the
merge`. Its mutation test, `python3
../pmtest/differential-test-bed/compare/health-state-mutants.py /`, breaks a copy
of the VDB five ways and one harmless way: every mutant is reported and the
control is not. Order (2) and newest version (3) cannot be read from a final
state; property 3 for binary packages is #688 and running the check after the
L3 and L32 cells is #689.

Backlog #688 (2026-11-08): charter property 3 (newest visible version) now
covers binary packages. `emerge --pretend -v --json` ends with an `options`
object (`usepkg`, `usepkgonly`, `getbinpkg`, `getbinpkgonly`, as given on the
command line); runnable: `emerge --pretend -v --json --usepkgonly dev-libs/
binaryonlypkg | grep -o '"options":{[^}]*}'` prints `"options":{"usepkg":false,
"usepkgonly":true,"getbinpkg":false,"getbinpkgonly":false}`, and the same with
`--usepkg` shows `"usepkg":true`. `health_checker.py` reads the local binary
index (`PKGDIR/Packages`) next to the repositories' ebuilds: a higher visible
binary than a merged binary is a failure in every mode, a higher ebuild is one
with `--usepkg` and not with `--usepkgonly`, a higher binary than a merged
ebuild is one only with `--usepkg`, and a binary whose baked USE differs from
the configured one is not a candidate. Without `options` (an older plan) a
higher ebuild beside a merged binary is a note. Pins: `python3 -m pytest
pytests-contract-suite/test_health_checker.py -q` in pmtest (119 tests; the
binary rules, the `options` key for both flags, and the mutation operator
`older_visible_binary`); Rust `candidate_options_json_names_the_four_binary_options`.
A remote binhost and a flat PKGDIR are not read: #690.

Backlog #686, #689, #690 (2026-11-08): three loose ends of the health work.
#686: `emerge -pvuDN --getbinpkg=n --backtrack=0 media-video/ffmpeg` used to
print a different `~llvm-core/llvm-23.1.4[llvm_targets_X=]` row per consumer on
each run (a hash-set walk of the consumer's atoms); `for i in 1 2 3 4 5 6; do
emerge -pvuDN --getbinpkg=n --backtrack=0 media-video/ffmpeg 2>&1 | md5sum;
done` now prints one md5 six times. #689: the L3 and L32 beds run
`health_checker.py --installed /` before and after each build or cell and fail
on what portuale introduced (Portage's run is the control); the wiring was
checked with `bash -n` and `compare/test-l3-concurrent-mock.sh` (51 passed), a
real L3/L32 run is still to be done. #690: property 3 reads the cached remote
binhost indexes and the PKGDIR files outside the index; `python3 -m pytest
pytests-contract-suite/test_health_checker.py -q` in pmtest (122 tests) pins
a cached `binrepos.conf` index, `PORTAGE_BINHOST`, and a `.tbz2` plus a
`.gpkg.tar` read for their slot.

#491 (second step, 2026-11-09): `emerge -uDpvN =kde-frameworks/kdbusaddons-6.31.0`
on the current host tree ends rc 0 with `backtrack: 5/20` and 30 packages
(Portage 3.0.83: rc 0, `2/20`, 29), where it was rc 1 with `20/20` and 71
packages with `openssl` 3.6.5 and 4.1.0 in one slot. The installed parents a new
child version must satisfy now include the world members the request does not
reach (their pending upgrade no longer excuses them), the dynamic-deps view of
every installed parent (`opencv`'s live `<media-video/ffmpeg-9:=`), and, on a
plain pass, the blocker-retry closure; an unsatisfiable built dep of a
merge-bound binary masks that binary instead of seeding its installed twin.
Run `target/release/portuale emerge -uDpvN =kde-frameworks/kdbusaddons-6.31.0;
echo rc=$?` and compare with `emerge` on the same request; the captures are in
`LLM/evidence/2026-11-09-491/` (taken before the fix). Unit tests: the three in
`tests/built_parent_update_probe.rs` and the `binary-twin` case of
`tests/unsat_probe.rs` (both fail on the old code). Left over: #695, #696.

#695 (2026-11-09): an installed consumer the request does not reach now keeps
its `[use]` dependency. `emerge -uDpvN =kde-frameworks/kdbusaddons-6.31.0` on the
host tree no longer plans `[binary Rg] app-misc/mime-types-2.1.54-1
USE="-nginx*"` (the installed `www-servers/nginx` needs `mime-types[nginx]`);
rc 0, like Portage, which removes that binary in its slot-conflict handler.
Two causes: `-D` ran the complete-mode re-walk with the USE-break table off,
and a break from a reinstall nobody requested by name was only reported, never
held back. A package requested by name keeps the conflict block and rc 1.
Run, in pmtest: `python3 -m pytest pytests-contract-suite -q -k f695`
(`dev-lang/f484-py` with `www-servers/f484-ng` in @world: no merge row);
unit test `reverse_dependency_constraints_enforces_a_use_break_when_only_a_dependency_pulls_the_reinstall`.
Left over: #696.

#696 (2026-11-10): a binary mask hides one build, not every build of that
version. `emerge -uDpvN =kde-frameworks/kdbusaddons-6.31.0` on the host tree now
plans `[binary gU] media-video/pipewire-1.6.11-3` (29 packages, 21 binaries, rc 0,
the same totals as Portage) instead of compiling `pipewire-1.6.11` from source:
when the newest build (4) carries a built `:S/SS=` dep that cannot be met, only
that build is masked, and build 3 stays a legal candidate. The mask is now
`!=cat/pkg-ver[binary:BUILD_ID]` and the filter runs before the per-version
dedup. Run `target/release/portuale emerge -uDpvN =kde-frameworks/kdbusaddons-6.31.0;
echo rc=$?` and compare with `emerge`; in pmtest, `python3 -m pytest
pytests-contract-suite -q -k test_696` (two builds of `app-misc/u257par-1`, the
newer one stale: `[binary N] u257par-1-3`, not `[ebuild N]`). Unit test
`binary_mask_hides_reads_only_marked_negatives_and_honours_the_build_id`. The
`@world` merge rows were not re-compared byte for byte against the previous
binary. Left over: #697.

#431 S2 (2026-11-10): `--solver=pubgrub` now offers the same keyword, licence and
`package.mask` suggestions as the default solver. When the strict solve has no
plan, the bridge re-solves over a pool relaxed one autounmask level at a time
(licence, then `~arch`, then masks, as the walk's `autounmask_levels`), and the
first plan that stands carries the change blocks and the `~`/`#` row markers.
Run `target/release/portuale emerge --solver=pubgrub --pretend
--autounmask-keep-keywords=n dev-libs/akk0a` in `pmtest/fixtures` (environment as in
`fixtures/` tests): it prints `[ebuild  N    ~] dev-libs/akk0b-1`, the
`akk0a-2` row and `=dev-libs/akk0b-1 ~amd64` under "keyword changes are
necessary", exit 1 — before this it printed `!!! All ebuilds that could satisfy
"dev-libs/akk0b" have been masked`. Same for `dev-libs/hardmaskedpkg
--autounmask` (mask) and `dev-libs/crossrepolicensepkg --autounmask
--autounmask-license=y` (licence). In pmtest,
`python3 -m pytest pytests-contract-suite -q -k suggests_keyword_license_mask`
compares stdout, stderr and exit code with the default solver on those four
cells; unit test `autounmask_levels_order_license_keywords_masks_least_invasive_first`.
The expected text is the default solver's, not a fresh Portage capture, and the L0
real-tree bed with `--solver=pubgrub` was not run. S1 (the informational
"updates/rebuilds have been skipped" warning on a solvable plan, `btparent`) stays a
documented cut: it needs backtracking state the engines lack.

#430 S1 (2026-11-10): `--solver=pubgrub` now plans binaries. With `--usepkg` the
bridge's pool takes the visible binaries the default walk would accept (same
respect-USE, user-patches, changed-deps and ebuild-visibility filters) and a
binary replaces the ebuild of its version, keeping the USE it was built with.
Run in `pmtest/fixtures` (environment as in the fixture tests):
`target/release/portuale emerge --solver=pubgrub -pv --getbinpkg=y --usepkg=y
dev-libs/remotebinpkg` prints `[binary  N g   ] dev-libs/remotebinpkg-1.0-1::gentoo
... USE="-rbfoo" 560 KiB`, rc 0, the same as the default solver; before this it
printed no plan for that atom, and `dev-libs/binebuildtie` showed an `[ebuild]`
row instead of `[binary  N g   ]`. In pmtest,
`python3 -m pytest pytests-contract-suite -q -k plans_binaries_like` compares
stdout, stderr and exit code on three cells; unit test
`load_versions_offers_a_binary_that_replaces_its_ebuild_under_usepkg`. Not yet
done: a built package's DEPEND/BDEPEND are still traversed (`dev-libs/binbdepconsumer`
still lists `binbdeponly`, #430 S2), `--usepkgonly` still offers ebuilds (S3), and the
L0 bed with `--usepkg` (S4) was not run.

#430 S2 (2026-11-10): the binaries `--solver=pubgrub` plans now behave like the
default solver's on build-time deps and on a stale ABI. A binary's recorded
DEPEND/BDEPEND are not traversed unless bdeps is on (`--usepkg` turns the `auto`
default off): in `pmtest/fixtures`, `portuale emerge --solver=pubgrub -pv
--getbinpkg=y --usepkg=y dev-libs/binbdepconsumer` now prints the single
`[binary  N g   ]` row without `binbdeponly`, as the default solver does (before:
two rows); with `--with-bdeps=y` both solvers still agree. A binary whose built
`mbabilib:0/1=` no longer matches the planned `0/2` provider is masked and its
ebuild planned: `emerge --solver=pubgrub --pretend --verbose --update --deep
--usepkg dev-libs/mbabicons` prints `[ebuild  N     ] dev-libs/mbabicons-1.0`
and no `[binary` row (S1 alone planned the stale binary, found by sweeping the
existing `--usepkg` cases). In pmtest: `python3 -m pytest pytests-contract-suite
-q -k "drops_a_built or went_stale"`; unit test
`a_binary_record_drops_build_time_deps_unless_bdeps_is_on`. The stale-binary check
itself has only the pmtest pin, no Rust unit test. Differences that remain on the
`--usepkg` cases (the `mbabilib` `r` marker and old sub-slot, `f484`'s extra `R` row,
the `=n` flag cases) predate binaries; `--usepkgonly` still keeps the ebuild pool (S3).

#430 S3 (2026-11-10): `--usepkgonly` now leaves `--solver=pubgrub` with binaries
and installed packages only, as the default solver does (and the explicit
`--usepkgonly=n`, which Portage treats as dropping the ebuild db). In
`pmtest/fixtures`, `portuale emerge --solver=pubgrub -pv --usepkgonly
dev-libs/newpkg` fails like `emerge -pv --usepkgonly dev-libs/newpkg` (an ebuild
exists, no binary does), and `-pv --usepkgonly=n dev-libs/pg367-top` and
`-pvuD --usepkgonly=n dev-libs/pg34-blib` give the default solver's output; before,
pubgrub planned source builds for all three. In pmtest, `python3 -m pytest
pytests-contract-suite -q -k usepkgonly_drops` compares stdout, stderr and exit code
on six cells; unit test `usepkgonly_offers_binaries_and_no_ebuilds`. Re-running the
existing `--usepkg` cells under both solvers leaves four differences, none about
binaries (`pg34-gone` with `--usepkg=n` twice, the `mbabicons` `r` marker and old
sub-slot, `f484`'s extra `R` row). The L0 bed with `--usepkg` (S4) was not run.

#430 S4 (2026-11-10): the L0 real-tree bed was run with `L0_PORTUALE_OPTS=--solver=pubgrub`
in both `L0_EMERGE_OPTS=-pv` and `-pv --usepkg` (`differential-test-bed/run/l0-resolver.sh`,
no bed change needed; 120 probes each), once on the tree with #430/#431 and once on a frozen
copy of the unmodified binary (`PMTEST_PM=portuale-bed PMTEST_NO_BUILD=1`, binary in
`/var/tmp/bedbin`). The portuale output is byte-identical on all 120 probes in both modes, so
the changes move nothing on the real tree. That is also the limit of the evidence: the container
has no usable binpkgs (no `[binary` row in any output), so the binary pool is covered by the
fixture pins, not by this bed. The unexplained graded findings both runs share (25 in `-pv`, 34 in
`-pv --usepkg`) are filed as #698.

#596 (2026-11-10): the `_unsatisfied_system_deps` gate is now run through the real dispatch loop,
not only as two pure functions. `cargo test --release -p portuale system_gate` builds S (`@system`,
`PDEPEND` on the slow X = `schedwait`, `sleep 8`) and U (`schedmark`, whose `src_compile` touches a
marker), runs `--jobs 2`, and compares U's start marker with X's vdb entry. Under
`--merge-wait-scope=deep` and `system` U starts only after X landed; under `none` and `toolchain`
(`schedsys` is no core-toolchain package) U starts beside X. Disabling `system_deps_hold_new_builds`
or the `wait_set.contains` arm in `note_landed` turns the first test red (both checked). The `/`
condition is simulated by the test seam `MergeOptions.system_gate_forced`, so this is portuale's
loop against its own rule, not a Portage capture: a bed cell with Portage's `emerge.log` order
(step 2 of #596) stays open only if doubt remains. The expectation rests on the charter's
healthy-installation property (no build against a half-merged system); Portage 3.0.83
`_system_merge_started` is the hint.

#676 (2026-11-10): an installed package reached only through a package the run merges is now a
consumer. On the Q19 ROOT (`p590vpar`, `virtual/p590vva`, `virtual/p590vvb`, `p590vprov-5.42`
installed, world = `dev-libs/p590vprov`), `emerge -p dev-libs/p590vpull` used to print
`U p590vprov-5.44` + `N p590vpull-2`, which leaves `virtual/p590vvb-1` (`5.42` or `5.38` only) without
an accepted provider and says nothing; it now prints `N p590vpull-1` and the skip block naming both
virtuals' `=5.42*`, the same plan host Portage 3.0.83 gives. Live check:
`pytests-contract-suite/test_emerge_pretend_contract.py -k test_676`; reverting
`live_reachable_consumers` turns it red (checked). The closure follows only the `||` arms the walk
took: taking all of them broke the #643/#647 pins. The expectation rests on the charter's
dependency-satisfied property; Portage's `_complete_graph` is the hint. With an empty world and no
`@system` the scope is still off (#700).

#697 (2026-11-10): a binary package whose own dependency cannot be met now yields to the ebuild
instead of failing the run. With one binary build of `app-misc/u257par-1` recording
`RDEPEND: app-misc/u701gone` (a package no repository has) and a fine ebuild of the same version,
`emerge --pretend --usepkg --binpkg-changed-deps=n app-misc/u257par` used to print
`emerge: there are no ebuilds to satisfy "app-misc/u701gone"` and exit 1; it now plans
`[ebuild  N     ] app-misc/u257prov-2` and `[ebuild  N     ] app-misc/u257par-1`, rc 0, the plan host
Portage 3.0.83 gives (`backtrack: 1/20`). Live check:
`pytests-contract-suite/test_emerge_pretend_contract.py -k test_697`; reverting the binary-marked mask in
`unresolved_dep.rs` turns it and the Rust test `missing_dep_trigger_masks_a_binary_parent_by_build` red
(checked). The expectation rests on the charter's dependency-satisfied property; Portage is the hint.

#698 (2026-11-11): a provider upgrade is no longer withheld when every installed package that pins the
old version can follow it. On a scratch ROOT where `dev-libs/p569prov` is at 5.42 and three installed
@world holders recorded the old pins (`p698rebuild` built `:0/5.42=` only, `p698reinst` pinned
`=p569prov-5.42*` with a tree ebuild that already accepts 5.44, `p698upg` pinned `=5.42*` and has a `-2`
that wants `=5.44*`), `emerge --pretend dev-libs/p569prov` plans the provider 5.44 together with an `R`
for `p698rebuild`, an `R` for `p698reinst` and a `U` for `p698upg`, and prints no skipped-update block,
with `--solver=portage` (the default) and `--solver=pubgrub` alike. Portage 3.0.83 keeps 5.42 with an
`R` and the block (Q31 in `LLM/portage-quirks.md`); on the real tree that is perl 5.42.2 held by 69
installed `virtual/perl-*` and `dev-perl/*` pins, each of which has a route to 5.44, so portuale plans
perl 5.44.0 and the 48 holders it reaches. With a holder that has no route (`p573virt`, whose tree ebuild
still pins `=5.42*`) the provider stays at 5.42, as before. Live check:
`pytests-contract-suite/test_emerge_pretend_contract.py -k test_698`; making `holder_has_route` return
`None` for every holder (`co_upgrade.rs`) turns the first test red (checked). The expectation rests on
the charter's dependency-satisfied property and "as up to date as it can be"; Portage is the hint only.

#699 (2026-11-11): `emerge -pu` now says when it holds an update back for an installed package's `[use]`
dependency. On a scratch ROOT with `dev-libs/w605x-1` installed with `w605flag`, a world consumer
`app-misc/w605conc-1` (`RDEPEND="dev-libs/w605x[w605flag]"`) and `w605x-2` visible with the flag off,
`emerge --pretend --update --deep @world` still plans no `w605x` row and exits 0, and now also prints
`NOTE: One or more updates were not merged because an installed package needs a USE flag:` with
`not merged: 2 (app-misc/w605conc-1 needs dev-libs/w605x[w605flag])` and
`Change USE: dev-libs/w605x +w605flag`. With the `||` consumer `w605cona` (`|| ( w605x[w605flag] w605y )`,
`w605y` installed) nothing is printed. Portage 3.0.83 fails the first root with the same USE hint; here the
plan is healthy so the exit code stays 0. Live check:
`pytests-contract-suite/test_emerge_pretend_contract.py -k test_699`; making `held_back_use_updates` return
an empty list turns the first cell and the Rust test `update_held_back_by_an_installed_consumers_use_dep_is_reported`
red (checked). The expectation rests on the charter's property 5 (say what the user can do); Portage is the hint.

#704/#705 (2026-11-11): measurements and triage only, no product code. The co-upgrade's second walk costs
about one more resolve on a probe where an upgrade is withheld and the holders can follow: in the bed
container `emerge -pv dev-lang/perl` takes 0.23 s with the pre-#698 binary and 0.53 s on `bc31ebc9`,
`kde-apps/kdecore-meta` 1.84 s and 3.68 s, while five probes with no perl in them stay within 1 %; in seven
of the ten slower cells the plan is unchanged, so the walk is dropped after it ran. The bed findings #698
left behind are sorted by cause: the default-solver run has 0 unexplained findings and 0 failing plans in
`l0-health.sh`, but 136 invariant violations (#713); the pubgrub run keeps 224 unexplained, of which two
are bridge defects (#714 misleading rows, #715 rebuilds merged before the perl upgrade) and 22 are legal
order differences; the `--usepkg` cell keeps 4 legal order differences that Portage itself introduces.
Four corpus records that had drifted since 2026-11-07 are blessed after review; the fifth is #711. Live
check: `python3 differential-test-bed/compare/resolve-compare.py differential-test-bed/logs/l0-20261111T110117Z
differential-test-bed/compare/known-divergences.yaml` prints `UNEXPLAINED : 224`. The verdicts rest on the
charter's properties; Portage's output is the comparison.

#701 (2026-11-11): the `@world` analysis in `crates/portage-world` (the engine behind `mrg --check-world`
and `--plan-world`) now has a test for each rule its entry in #684 lists. Run
`cargo test --release -p portage-world`: 46 tests pass, among them one per rule: newest version first and
repository priority as the tie-break, `=`, `<` and `~` narrowing, `||` taking the installed branch, the four
relative USE dependency forms, an unneeded slot against an invalid one under `unique`, the five rebuild sets,
and a result that is the same at 1, 2 and 8 threads. Each test was seen to fail when its rule was broken
(for instance reversing the version comparison, or making `parallel_map` return results in completion
order). The expected values come from PMS `dependencies.tex` and `names.tex` and from the charter, not from
Portage. The unique, thread-count and unneeded-slot rules are reachable only through the library (#706), and
the set tests use their own `sets.conf`, so they show the set engine works, not that Portage's shipped
definitions are right.

#704 (2026-11-11, decision): the co-upgrade's second walk stays as it is. Live check, in the bed
container: `emerge -pv dev-lang/perl` takes 0.23 s before #698 and 0.53 s after, `emerge -pv app-text/texlive`
0.92 s and 1.89 s with the same 146 rows, a full `@world` update 0.85 s and 0.87 s, and five probes without
perl 0.99 to 1.01 times. The cost is one extra resolve, paid only when an upgrade is withheld and every holder
can follow it; the 18 holders of perl pins that the world does not reach on the measuring host are left
unprotected, as before #698. The numbers and the rows they come from are in the `#704` entry of
`LLM/backlog-tasks.md`.

#715 (2026-11-11): `--solver=pubgrub` now merges a provider before the packages that are rebuilt for it. On
the shape `dev-libs/p715prov` (version 2 builds with an uninstalled `p715lib`) with two installed holders of
`p715prov:=` in the world, `emerge --pretend --solver=pubgrub dev-libs/p715prov` printed `p715lib`, the two
holders as `rR`, then `p715prov-2`, which builds the holders against the old provider again; it now prints
`p715lib`, `p715prov-2`, then the holders, as the default solver does. Live check:
`pytests-contract-suite/test_emerge_pretend_contract.py -k test_715` and `cargo test --release -p portage-repo p715`;
restoring `deps: Vec::new()` in `slot_operator_rebuild_entries` turns the pubgrub variants red (checked). On the
bed, `L0_PORTUALE_OPTS=--solver=pubgrub l0-resolver.sh` has no `rR` row before the perl upgrade in the ten
cells that had 18 to 31 of them. The expectation rests on charter property 2 and PMS `dependencies.tex`,
"Slot dependencies"; the default solver already ordered it this way (Portage not probed on this shape).

#713 (2026-11-11): the plan now says why a package is in it when the only reason is an upgrade. On the scratch
ROOT of the #698 pin, `emerge --pretend --json dev-libs/p569prov` lists the three holders (`p698rebuild`,
`p698reinst`, `p698upg`) with `requested: false` and `required_by: [dev-libs/p569prov]`; before, `required_by` was
empty and the bed's output invariants reported 6 violations on that document, none now. On the L0 bed the
default solver has 0 invariant violations (136 before) and exits 0. Live check:
`pytests-contract-suite/test_emerge_pretend_contract.py -k test_713` and `cargo test --release -p portage-repo p713`;
removing the line that sets the parent in `resolve/driver.rs` or in `resolve/assemble.rs` turns the matching Rust
test red (checked). The expectation rests on charter property 5 and the project's own output invariants; Portage is
not consulted. Pubgrub holders and `--tree` are #718.

#703 (2026-11-11): a holder that cannot follow an upgrade is now named where nothing else names it. On the scratch
ROOT of the #698 pin (installed `p573virt-1` pins `=p569prov-5.42*`, no visible version accepts 5.44),
`emerge --pretend --solver=pubgrub dev-libs/p569prov` keeps the provider at 5.42 and prints `NOTE: One or more updates
were not merged because an installed package cannot follow them:` with `installed: 5.42`, `not merged: 5.44
(dev-libs/p573virt-1 needs =dev-libs/p569prov-5.42*)` and `No visible version of dev-libs/p573virt accepts
dev-libs/p569prov-5.44.`; before, pubgrub printed nothing. The default solver already prints the skipped-update
block naming the holder, so it prints no second note. Live check:
`pytests-contract-suite/test_emerge_pretend_contract.py -k "test_698 or test_703"` and
`cargo test --release -p portage-repo p703`; forcing `holder_has_route` to `Some` turns both solvers' pins red
(checked). The expectation rests on charter property 5; Portage prints the block only. On the L0 bed the default
solver has 0 invariant violations; pubgrub keeps the 8 `plain != --json` ones it had before.

#702 (2026-11-11): `--solver=resolvo` and the perl co-upgrade, recorded as a cut (CUT-12). On the scratch ROOT of the
#698 pins (`p569prov-5.42` installed, 5.44 in the tree, three holders in the world), `emerge --pretend
--solver=resolvo dev-libs/p569prov` prints no merge row and exits 0, and so do `--update --deep dev-libs/p569prov` and
`--update --deep dev-libs/p698upg`; `dev-libs/p590vpull`, which is not installed, still merges. Resolvo keeps
installed packages as they are: no holder is left without its dependency, and there is no upgrade for the holders to
follow, so nothing was wired. Live check: `pytests-contract-suite/test_emerge_pretend_contract.py -k test_702`; the
pin goes red once resolvo plans an upgrade of an installed package. Source: the capture itself, Portage not
consulted. Resolvo not upgrading installed packages is the engine-side gap the #211 pin docstring already mentions.

#700 (2026-11-11): an installed consumer is protected also when the world is empty. On the scratch ROOT of the #676 pin with
`world = []`, `emerge --pretend dev-libs/p590vpull` used to plan `U dev-libs/p590vprov-5.44` and `N p590vpull-2`, leaving the
installed `virtual/p590vvb-1` (`=p590vprov-5.42*` or `=5.38*`) with nothing that satisfies it and no warning; it now plans
`N p590vpull-1` only and prints the skip block naming `virtual/p590vvb-1`. `--solver=pubgrub` holds 5.44 back too and names the
holder in the #703 NOTE; it also prints an `R p590vprov-5.42` row (#729). Live check:
`pytests-contract-suite/test_emerge_pretend_contract.py -k test_700` and `cargo test --release -p portage-repo p700`; both
solvers' pins and the Rust test fail on the previous commit (checked). The expectation rests on charter property 1; Portage was
not consulted for this shape.

**2026-11-11 — #729: a provider the pubgrub bridge holds back prints no `R` row.** The holder pass pins the installed version with an extra `=cat/pkg-ver` atom; the non-selective rule "an installed requested package is rebuilt" turned it into `[ebuild   R    ]`. The atom is now dropped from the rebuild set unless the user asked for it. Check: `emerge --pretend --solver=pubgrub dev-libs/p590vpull` on the #676 ROOT with an empty world (`test_700_empty_world_still_protects_an_installed_consumer[pubgrub]`) merges only `N p590vpull-1`, with the #703 NOTE naming `virtual/p590vvb`. Oracle: charter property 5 (messages help).

**2026-11-11 — #706: `mrg --check-world` rules reachable by a user.** `mrg --check-world --future-options=check-world-unique,check-world-unneeded` on a world holding `dev-libs/w701dup` and `dev-libs/w701two` exits 1 with `INVALID dev-libs/w701dup:0` and lists `UNNEEDED dev-libs/w701two:1`; without the option the same world exits 0 and prints neither. `check-world-threads=N` changes the time, not the report. The option, its stages and its precedence (default, `make.conf`, `PORTUALE_FUTURE_OPTIONS`, command line) are in `docs/future-options.md`. Oracle: the charter (properties 1, 3, 5).

**2026-11-12 - #717: a long ROOT path in the `--keep-going` notice wraps where Python's `textwrap` wraps.** A word longer than the room left on the line is cut after its last hyphen that fits (`TextWrapper._handle_long_word`), not at the column. Check: `python3 -m pytest pytests-contract-suite/test_portuale.py -k test_emerge_keep_going_endgame_matches_portage --basetemp=/var/tmp/p715-backlog-700-705-2026-11-11-evidence-x` (the path that failed on 2026-11-11) now passes, and `cargo test --release -p portuale wrap_words` pins the same lines. The preserved-symlink and stale-env notices share the one wrapper. Oracle: Python `textwrap` as used by Portage's `Scheduler.py`, as a hint; charter property 5 (output does not depend on where the user's ROOT is).

**2026-11-12 - #727: a plain request leaves a perl-style provider where it is.** `emerge -pv dev-lang/ruby` on the bed tree plans 62 new packages and keeps perl 5.42.2, with both solvers, as Portage does (111 packages with `perl U` before). The #698 co-upgrade still applies when the request names the provider (`emerge -pv dev-lang/perl`: 49 rows) or is an `--update --deep`. Check: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_727` and `cargo test --release -p portage-repo p727` (both solvers; the Rust test fails on the previous commit). Oracle: the owner decision of 2026-11-12 (smallest plan), Portage 3.0.83 `_want_update_pkg` as a hint, charter property 1 (the provider stays, so its holders keep their pins).

**2026-11-12 - #728: a package rebuilt for a new sub-slot takes its best visible version.** `emerge -pv --usepkg dev-lang/perl` on the bed tree plans `U perl-core/File-Temp-0.231.200 [0.231.100-r1]` and `U virtual/perl-File-Temp-0.231.200 [0.231.100-r1]` with both solvers (it planned `rR` of the installed versions), 8 rows as Portage. Check: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_728` and `cargo test --release -p portage-repo p728` (both fail on the previous commit). Oracle: charter property 3, Portage 3.0.83 `emerge -pv --usepkg dev-lang/perl` as a hint (`r U` rows; `_want_update_pkg` counts the auto-rebuild set as an argument).

**2026-11-12 - #718 (a): the pubgrub holders name the provider as their parent.** `emerge --pretend --solver=pubgrub --json dev-libs/p569prov` on the #698 root now lists `p698rebuild`, `p698reinst` and `p698upg` with `requested: false` and `required_by` = `dev-libs/p569prov` (it was empty), as the default solver does since #713; `--tree` is unchanged by decision. Check: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_718` and `cargo test --release -p portage-repo p718` (the Rust test and the pin fail on the previous commit, checked with the 2026-11-12 binary). Oracle: the project's own output invariants (`output_invariants.check_json`) and charter property 5.


**2026-11-12 - #731 and #726: the bed runs the pubgrub modes with pubgrub and knows which solver a run used.** `L0_PORTUALE_OPTS=--solver=pubgrub PMTEST_PM=portuale-bed PMTEST_NO_BUILD=1 differential-test-bed/run/l0-resolver.sh` (in pmtest) now passes the option to the `--tree`, `--quiet` and `--json` runs too, so the output invariants read the pubgrub plan: the seven `plain merge list != --json entries` lines are gone and 71 other lines show (`--tree` nests a row under a parent that `required_by` does not list, #732, and a root at depth 1 without a parent row, #733). The run directory now holds `run-options.json` (the effective `L0_*` options), `pm.json` carries `binary_sha256`, and `l0-report.txt` prints a `## run options` block; allowlist entries can carry `solver:` and `usepkg:` and `layer: l0-pubgrub` explains pubgrub runs only. Result on the same binary: default bed 91 clean / 0 unexplained / 0 violations (unchanged), pubgrub bed 63 clean / 151 unexplained (all `use`, #714), down from 207. Check: `python3 differential-test-bed/compare/test-count-categories.py` in pmtest prints `ALL OK`; `python3 differential-test-bed/compare/resolve-compare.py differential-test-bed/logs/<pubgrub run>` regrades a stored run. Oracle: charter properties 2 and 5, the project's own output invariants.


**2026-11-12 - #730: `--solver=pubgrub` no longer plans a virtual whose only matching `||` arm names a package with no ebuild.** The bridge now drops, before the entries reach the `portage-atom-pubgrub` crate, every `||` arm that names a cp with no ebuild in any repo and no installed instance (a group left with no arm stays whole, so the miss is still reported). With perl held at 5.42 by a plain request, `emerge -pv --solver=pubgrub dev-libs/p727top2` (pmtest `ROOT` of the #698 fixtures) plans `dev-libs/p727virt-1`, the virtual that accepts the kept provider, like the default solver; before, it planned `p727virt-2` (`|| ( =p569prov-5.44* ~p727core-2 )`, `p727core` does not exist) beside the old provider. Check: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_727_a_kept_provider` in pmtest (both solver cases pass, the xfail is removed) and `cargo test --release -p portage-repo p730` here. Oracle: charter property 1.


**2026-11-12 - #714: `--solver=pubgrub` rows are compared with the installed package.** An upgrade, downgrade or new-slot row of `--solver=pubgrub` now carries the same markers as the default solver's: `emerge -pv --solver=pubgrub --update dev-libs/upgradeusepkg` (pmtest fixture tree) prints `USE="added%* keep -change* (-drop%)"` (it printed every flag plain and no `(-drop%)`), `-p` shows only the changed flags, an ebuild row prints the bytes still to fetch (`dev-libs/fetchrestrictmissingpkg`: `13 KiB`, it printed `0 KiB`) and the `[oldver]` bracket of an upgrade shows the installed sub-slot (`[1.0:0/1::testrepo]`, not the new `0/2`). The bridge reuses the default solver's choice of the version a row is diffed against (`display_versions`), so there is one rule and one place. Check: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_714` in pmtest (red on the previous binary for the pubgrub cases, green now) and `cargo test --release -p portage-repo p714`. Oracle: the default solver's rows for the same atoms, charter property 5.


**2026-11-12 - #733: `--solver=pubgrub --tree` no longer indents a requested row under a hidden parent.** A kept installed package that is not expanded (no `--deep`) is a leaf in Portage and in the default walk: its dependencies are not in the plan. The bridge gave such entries their md5-cache dependency edges, so for `dev-build/ninja` (`PDEPEND=app-alternatives/ninja`, whose `reference? ( >=dev-build/ninja )` points back) the tree nested the requested reinstall under the hidden installed `app-alternatives/ninja` and printed it one level deep with no parent row. Now the leaf entry has no `deps`. Check: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_733` in pmtest (fixtures `dev-libs/p733top` and `p733dep`; the pubgrub case printed `R    ]  dev-libs/p733top-1` with two spaces on the previous binary) and `cargo test --release -p portage-repo p733`. Oracle: the project's output invariant (a depth-1 row has a parent row), charter property 5.


**2026-11-12 - #716: the pubgrub plans pass the health checker's dependency checks.** `--solver=pubgrub --json -v` entries carried no `dependencies`, `iuse`, `use`, `required_use` or `sub_slot` (the default solver's do), so `health_checker.py` evaluated a planned package with no USE and reported 122 `runtime-deps` and 4 `blocker` findings in 22 plans, for example `sys-apps/systemd` PDEPEND `>=sys-apps/dbus-1.9.8[systemd]` against the planned `dbus`. The plans were right; the bridge now fills the fields from the record it solved. Check: `L0_PORTUALE_OPTS=--solver=pubgrub PMTEST_PM=portuale-bed differential-test-bed/run/l0-health.sh` in pmtest (see the backlog entry for the numbers) and `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_716`. Oracle: the checker's own contract (charter property 1) and the default solver's JSON for the same atom.


**2026-11-12 - #732: the pubgrub `--tree` and `required_by` agree.** The 67 `--tree nests X under Y, which is not in either's required_by` lines of the pubgrub bed (41 in the `dev-lang/perl` cell) had three causes: 26 non-holder rows were invented edges of installed leaves (fixed by #733), 41 were co-upgrade holders whose `required_by` names the moved provider while `--tree` follows the real dependency edge (owner decision: the invariant accepts a package whose own dependencies name the holder; `required_by` stays), and one row had a real second dependent that `required_by` lacked (the bridge now fills `required_by` from the same edges the tree uses, `complete_required_by`). Check: `python3 differential-test-bed/compare/check-invariants.py differential-test-bed/logs/<pubgrub run>` in pmtest (2 lines left, #736) and `python3 -m pytest pytests-contract-suite/test_output_invariants.py -k "holder or nesting"`. Oracle: the project's output invariants, charter property 5.


**2026-11-12 - #735: pubgrub tells the user which file to fetch by hand.** `emerge -pv --solver=pubgrub dev-libs/fetchrestrictmissingpkg` printed `[ebuild  N     ]` and no `Fetch Restriction:` line, so a `RESTRICT=fetch` package gave no warning that its distfile must be put in DISTDIR first. The bridge now evaluates `RESTRICT` against the pick's USE and checks the Manifest files in DISTDIR, as the default solver does: `[ebuild  N F   ]` and `Fetch Restriction: 1 package (1 unsatisfied)`, or `f` and no suffix when the file is present. Check: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_735` in pmtest and `cargo test --release -p portage-repo s735`. Oracle: the default solver's output and the existing `Fetch Restriction` pin (Portage output.py, getfetchsizes), charter property 5.


**2026-11-12 - #736: a withheld provider that nothing needs is not a plan entry.** `emerge -pv --json --solver=pubgrub virtual/perl-ExtUtils-MakeMaker` (installed; its newer version needs the new perl, which the installed holders keep back) listed `dev-lang/perl` as an `already_installed` entry that nobody requested and nothing required, so the invariant checker reported an unexplained row. The pin that withholds the provider has done its work once the plan has no dependent for it, so the bridge drops the entry; when a dependent exists (the default solver reinstalls the virtual) the entry stays with its parent. Check: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_736` in pmtest (fixture shape: installed `dev-libs/p727virt-1` on the #698 root) and `python3 differential-test-bed/compare/check-invariants.py differential-test-bed/logs/<pubgrub run>` (0 violations). Oracle: the output invariants, charter property 5.


**2026-11-12 - #711: the stale-binary case spends one backtrack again.** `emerge -pv --usepkg dev-libs/somaskparent` printed `backtrack: 2/20` since #696. The product was right and the fixture was not: the `Packages` index stanza for the stale `somaskchild` gpkg named no `PATH`, so the pool held the same binary twice (the file without a build id, the stanza as an orphan with `BUILD_ID: 1`), and a mask that names a build hides only one of them. The stanza now names its file. Check: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_711` in pmtest (`backtrack.restarts == 1`; it reads `2` with the old stanza). Oracle: Portage keys the mask by package object (depgraph.py, `_slot_change_backtrack`), so one binary is one mask.


**2026-11-12 - #734: the perl allowlist entries name their rows.** `l0-perl-co-upgrade-698` matched any finding with "perl" in it on ten cells, for both solvers, and `-consequences` also hid every `order` difference there; it had already hidden #727. The entries now list the exact rows of the current runs (48 extra packages and one missing row in the `dev-lang/perl` cell, the two skipped-update rows, the two totals rows, two pubgrub-only rows of the `virtual/perl-ExtUtils-MakeMaker` cell), and the comparator pairs the slot-less rows of one package by version, which retires the two interim `multislot-row-collapse` entries. Check: `python3 differential-test-bed/compare/test-count-categories.py` in pmtest, and replay a stored run without a bed: copy `differential-test-bed/logs/<run>` to a scratch directory, delete its `l0-report.*`, then `python3 differential-test-bed/compare/resolve-compare.py <copy> differential-test-bed/compare/known-divergences.yaml` (0 unexplained on the default and the pubgrub run of 2026-11-12). Oracle: the charter (an allowlist entry hides only what it names) and the health run.

**2026-11-12 - `experiment-tree-diagram`: the dependency tree of packages or sets as a diagram.** A new experiment crate (not a default workspace member, like `experiment-pre-sort-atoms`; build it with `cargo build --release -p experiment-tree-diagram`) prints Graphviz DOT on stdout, so `experiment-tree-diagram --depth 2 app-editors/nano dev-vcs/git | dot -Tsvg > tree.svg` gives a vector diagram. Only the two text/vector forms the owner allowed exist; Mermaid and d2 were weighed and dropped because neither can be told which packages share a row (DOT's `rank=same` can), and `dot` is already on the hosts. Targets are atoms or `@sets` (`@world`, `@system`, `@profile`, user sets); the walk is `portage-world`'s first pass, extended in the same slice with `World::edge_kinds` (which `*DEPEND` variables stand behind each edge, as bits of `DEP_KEYS`), `Options::targets` (start from these instead of `@world`) and `seed_sets` (`@system`, `@profile` and `@selected` each on their own). What the picture says: dependents are above their dependencies, one row per build level (`levels.rs`: a package sits one row above the highest package it waits for, so a row can be built in parallel; `DEPEND`, `BDEPEND`, `RDEPEND` and `IDEPEND` make a package wait, `PDEPEND` never does and is drawn `constraint=false`; a cycle is cut at a run-time edge first). Every kind has its own arrow: `DEPEND` blue, `RDEPEND` green with an open head, `BDEPEND` red dashed, `PDEPEND` purple dotted, `IDEPEND` orange dashed with a circle head. `DEPEND` and `RDEPEND` on the same pair merge into one arrow of two parallel lines (blue and green); any other combination, `DEPEND` with `BDEPEND` included, stays as separate arrows in different colours. A package takes the look of the most important set it belongs to, in the owner's order `@system` (red, double border), `@profile` (orange, rounded), `@world` (green, thick border), everything else (white); a set claims a package by name and slot, the atom's version is not compared. A legend is part of the diagram. Build-time dependencies of installed packages are followed by default (a package already installed would otherwise show no `BDEPEND`); `--without-bdeps` restores Portage's rule. `--kinds all|KIND[,KIND]...` (default `all`, also `tutte`; names in any case, e.g. `--kinds depend,bdepend`) draws only the chosen kinds: the rows still come from every dependency, so a row still means "buildable at the same time", and a package left with no drawn arrow is dropped unless it was asked for (`app-editors/nano dev-vcs/git --depth 2` is 68 packages with `all`, 54 with `--kinds BDEPEND`). `--bundle` joins the arrows of one kind that reach the same package from two or more packages into a small dot (`shape=point`) just above it and goes on as one arrow, so a package everybody needs has one long arrow instead of a fan (it adds one edge per join, so it tidies the picture but does not remove arrows or crossings). `--reduce` hides every ordering arrow a longer path already implies (`a -> b -> c` makes `a -> c` redundant), whatever its kinds, computed on the kinds drawn so no arrow hides behind one that is not shown, and `PDEPEND`/cycle-cut arrows neither count as a path nor are hidden; on `app-editors/nano dev-vcs/git --depth 2` it takes the arrows from 236 to 139 (96 with `--kinds depend,rdepend`), and unlike `--bundle` it is what makes the picture readable; the price is that a direct dependency a path implies is no longer drawn. `--jobs N` (also `--jobs=N`) numbers each package with the build step it falls in when N builds run at once (label `[n] cat/pkg-ver`): a package starts in the first step after everything it waits for finished, the ready ones beyond N are picked by longest chain of dependents above, then by name; with `--jobs 1` every number differs, with more two packages can share a number and are built together. Every package counts as one step (a round, not a duration), a package installed at the chosen version is labelled `[x]` and one with no version to choose `[!]`; neither is numbered or makes others wait, and the numbers come from every dependency whatever `--kinds`/`--reduce` draw. Live: `app-editors/nano dev-vcs/git --depth 2` is 68 packages in 68 steps with `--jobs 1`, 34 with 2, 18 with 4 (the number of rows); a script over the DOT found no ordering arrow whose dependency has the higher number and never more than N packages in one step. `--depth N` keeps only the packages within N dependencies of a target, because `dot` needs about 25 s (with the `nslimit=4` the output sets) on the 535 packages `nano` reaches and the picture is unreadable anyway. Known cuts: a repository without `metadata/md5-cache` adds no dependencies (no aux-metadata provider is registered); a set atom's version is not compared. Check: `cargo test --release -p experiment-tree-diagram` (levels and DOT text) and `cargo test --release -p portage-world a_target_is_followed_and_each_edge_knows_its_dependency_kind` (fixture `dev-libs/odw0a`, one package per `*DEPEND` variable); live, `target/release/experiment-tree-diagram --depth 1 app-editors/nano | dot -Tsvg -o /dev/null` renders. Oracle: the PMS dependency-variable meanings (`3rdparty/gentoo/proj/pms/`), the charter's "healthy installation"; Portage's output is not compared.

**`mrg --check-world` says what it could not read, and prints findings a program reads (#692, plan `02.692` slices A1 and A2, 2026-11-12).** An ebuild that is on the path of `@world` and whose metadata cannot be read (no cache entry and it cannot be sourced) is now a row `UNREADABLE <cpv>  (<reason>)`, the summary gains `, N not read` when N is not zero, and the exit code is 1: a check that silently dropped what it could not see would call a tree clean that it never looked at (the health skill's rule that a blind spot is never "healthy"). `--json` prints one object per finding, in the shape `health_checker.py` uses (`property` one of `world-invalid`, `world-no-match`, `world-unneeded`, `checker-limitation`; `package`, `atom`, `reason`), then the summary `{"atoms","slots","unsatisfiable","not_read"}`; the text rows and the JSON lines come from one list. Live on this host: `mrg --check-world` exits 1 with `NO MATCH app-misc/mime-types[nginx]  <- www-servers/nginx-1.31.7-r1` and `check-world: 4535 atoms, 2297 package slots, 1 unsatisfiable` in about half a second; `--json` ends with `{"atoms":4535,"slots":2297,"unsatisfiable":1,"not_read":0}`. Check: `cargo test --release -p portuale check_world` (among them `an_unreadable_ebuild_fails_the_check`, `json_of_an_unreadable_ebuild_is_a_checker_limitation`, `the_thread_count_does_not_change_the_answer`). Oracle: charter property 1; PMS `metadata-cache.tex` for what a cache entry is; Portage's output is not compared.

**The world check has mutants (#692, slice A3, 2026-11-12).** `../pmtest/differential-test-bed/compare/check-world-mutants.py` copies a tree, breaks it once per operator and requires `mrg --check-world --json` to exit 1 with a finding that names the broken package: `mask_best`, `drop_keyword`, `raise_bound`, `remove_package` (expected `world-invalid` or `world-no-match`) and `unreadable` (expected `checker-limitation`); the control `harmless` masks a package nothing reaches and must change nothing. A mutation that changes no file is an error, never a kill, and the unmutated copy must first give the result of the original tree (the copy keeps symlinks; #449 is why). Live: `PORTUALE_BIN=target/release/portuale python3 ../pmtest/differential-test-bed/compare/check-world-mutants.py` prints `6/6 good`, each mutant with the files it changed. Check: `python3 -m pytest pytests-contract-suite/test_check_world_mutants.py` in pmtest (four tests, one of them a mutant the check must not report, which has to survive). Oracle: charter property 1, by construction of each mutant; Portage is not involved.

**Three views of one `@world` side by side (#692, slice A4, 2026-11-12).** `../pmtest/differential-test-bed/compare/world-crosscheck.py RESOLVER.json FAST.json [--check CHECK.jsonl]` compares the resolver's plan, the fast plan and the check, and labels each difference: `[judge]` for one slot with two "best" versions, for a world atom the check finds no version for while a plan holds one, and for a clean check next to a resolver that gave up; `[note]` for a slot only one plan lists. It exits 0: a difference is something to judge against the charter, not a failure. The L0 health bed (`run/l0-health.sh`) now captures `WORLD_resolver-nobin`, `FAST_world.json` and `world/check-world.jsonl` and prints a "world cross-check" section; the fast plan is shown and does not gate. Live on this host against the resolver's `-pvuDN --getbinpkg=n @world` capture: no `world-version-differs`; two `world-invalid-but-planned` lines for `app-misc/mime-types[nginx]` (both plans keep 2.1.54 installed, and the line says USE dependencies are not judged, so the check and the plans do not contradict each other); 5 slots only the resolver lists (#739, #740) and 102 reinstalls only it lists. In the bed container (`logs/l0-health-20261112T182116Z`, before the rebuild rows): 584 atoms, 409 slots, 0 unsatisfiable; 9 resolver-only slots and 56 resolver-only reinstalls without binaries. Check: `python3 -m pytest pytests-contract-suite/test_world_crosscheck.py` in pmtest. Oracle: charter properties 1 and 3; the script shares no code with `portage-world`.

**`mrg --plan-world --sort depend` follows the PMS on post dependencies, and the plan is a document the health checker judges (#693, slices B1 and B2, 2026-11-12).** `World::edge_kinds` records which of `DEPEND`, `RDEPEND`, `PDEPEND`, `BDEPEND`, `IDEPEND` names each edge, and `World::ordering_edges()` leaves out an edge only a `PDEPEND` names, because a post dependency is merged "at some point before the package manager finishes the batch" (PMS `dependencies.tex`) and so orders nothing. `--json` prints one line `{"entries":[...],"kept":[...],"request":["@world"],"aborted":null}` in the shape of `emerge -pv --json`; `request` is what lets the checker judge property 3 (newest visible version). Live: `mrg --plan-world --json --sort depend > plan.json && python3 ../pmtest/pytests-contract-suite/health_checker.py --vdb /var/db/pkg plan.json` gives `"findings": []` on this host (it gave 15 failures before the rebuild rows of the next paragraph). Check: `cargo test --release -p portage-world a_post_dependency_does_not_order` and `-p portuale json_rows_equal_text_rows_in_order`. Oracle: PMS `dependencies.tex`; charter properties 2 and 3 through `health_checker.py`.

**The fast plan rebuilds the consumers of a slot operator (#693, slice B3, 2026-11-12).** A package kept at its installed version gets a row `[ebuild   R    ]` when a `:=` dependency recorded in its VDB entry names a sub-slot that the plan changes (PMS `dependencies.tex`, slot operators: `:=` binds to the slot and sub-slot of the best installed match, `:*` does not), placed after the provider; the walk is repeated until the set stops growing. With the alpha future option `plan-world-newuse` a kept package whose installed `USE`, cut to the `IUSE` of that version, differs from the configured one is rebuilt too (owner decision Q4). The rows are computed only for the plan (`Options.rebuilds`), so `--check-world` does not pay for them. Live: `mrg --plan-world --sort depend` prints 246 rows here (234 `U`, 2 `N`, 10 `R`, the consumers of `dev-lang/perl:0/5.42=` among them) in under a second and the checker's 15 failures are gone; with `--future-options=plan-world-newuse` one more row. A package whose binding was already stale before the plan is not listed (#741). Check: `cargo test --release -p portuale a_slot_operator_consumer_is_rebuilt_after_its_provider a_changed_use_rebuilds_only_with_the_future_option` (cargo takes one filter: run them one at a time). Oracle: PMS `dependencies.tex`; charter properties 1 and 2 through `health_checker.py`.

**`mrg --plan-world=emptytree`, and both plans say what they did not check (#693, slices B4 and B5, 2026-11-12).** `--plan-world` takes an optional mode: `update` (the default) or `emptytree`, any other word a usage error (exit 2) that names the two. `emptytree` lists every slot `@world` reaches: `N`, `U`, `D`, or `R` for an installed version that stays; build dependencies are followed for every package, because everything is built. Standard error carries two lines, the count and order, then `not checked: blockers, REQUIRED_USE, slot conflicts, USE rebuilds; run 'mrg -puDN @world' for the full plan` (no `USE rebuilds` with `plan-world-newuse` on or in `emptytree`, whose full plan is `mrg -pe @world`); standard output stays rows only. Live: `mrg --plan-world=emptytree` prints 2177 rows here (9 `N`, 241 `U`, 1 `D`, 1926 `R`) in about a second, and the checker on its `--json` finds one failure, `www-servers/nginx` asking `app-misc/mime-types[nginx]`, the atom `--check-world` reports, plus three `checker-limitation` notes. `-up @world` (no `--deep`) is not built, by owner decision Q5: without the deep walk the fast model is only a filter on rows and can hide a needed upgrade. Human documentation: `docs/world-check-and-plan.md`. Check: `cargo test --release -p portuale plan_world` and `python3 -m pytest pytests-contract-suite/test_plan_world.py` in pmtest. Oracle: charter property 5 for the second line (pinned text only; property 5 still has no checking program); the PMS dependency classes for which edges an everything-is-built plan follows.

**Close-out of plan `02.692` (#692, #693, 2026-11-12).** The L0 health bed after all slices (`../pmtest/differential-test-bed/logs/l0-health-20261112T224433Z`, exit 0): 122 plans, 113 checked, 0 with a failure portuale introduced; `check-world: 584 atoms, 409 slots, 0 unsatisfiable`; against the resolver without binaries the fast plan lacks 2 slots (`sys-devel/gcc:16`, `sys-devel/binutils:2.47`, #739) and 22 reinstalls, down from 9 and 56 before the rebuild rows. The fast plan itself is shown apart and does not gate: the checker finds 10 `build-order` failures in it there (#743), none on this host. Code size, tests included: `check_world.rs` 282 -> 601 lines (88 -> 261 without tests), `plan_world.rs` 241 -> 623 (159 -> 305 without tests), against base `d99dd587`; the plan's hope that the shared helper would keep the two files near their old size did not hold, the new features (JSON, unreadable rows, modes, rebuild rows, the second summary line) are most of the growth. Left open with numbers: #739 (new slot of an atom without a slot), #740 (openssl 3 -> 4 and the reinstalls only the resolver lists), #741 (a `:=` binding stale before the plan), #742 (`emptytree` and a second installed slot), #743. Check: `sh LLM/tools/gate.sh` (3487 Rust tests, 4933 pmtest tests, none failed, at `561ce17b` / pmtest `0149dbc`). Oracle: the charter's properties through `health_checker.py`; Portage's plan is a comparison, not the expected value.

**2026-11-12 - #737: a kept consumer of a moved sub-slot rebuilds, and a weak blocker the plan itself removes is a note.** On the host `-pvuDN @world` plan the checker reported 922 `build-order` findings around the `openssl` 3.6.5 -> 4.1.0 move: `cargo-c-0.10.25` keeps `openssl:0/3=` but has no merging entry, so the same-slot arm (complete-mode reachability only) never saw it. A kept orphan — installed, no merging entry, outside the pass scope and unwalked — now enters the same-slot scope when its own `:=` sub-slot pin names the moved sub-slot (the `SubslotChangedSet` shape); it is a fallback per provider, so an orphan-only edge on a provider an in-scope consumer already pins stale never fires (the first, wider shape regressed 8 tests and was narrowed the same day). The checker's half: a weak (`!`) blocker matching a package the plan replaces later is now a `cycle-noted` note instead of a failure — only a strong (`!!`) blocker fails (PMS 8.3) — and a need met only by a later merge is documented as a checker limitation, allowlisted for the host `@world` run. Check: `cargo test --release -p portage-repo tests::rebuild_scan` (21 passed, 0 failed) and, in pmtest, `python3 -m pytest pytests-contract-suite/test_health_checker.py -q` (129 passed; fixtures `dev-libs/w737compat`, `dev-libs/w737old`). Oracle: the checker written from the PMS (Portage is not run); the one genuine plan defect in the capture, the `runtime-deps` row for `cargo-c`, is closed by the planner fix scheduling the missing rebuild.

**2026-11-12 - #737 review correction.** The #737 paragraph above claims a kept-orphan planner arm that rebuilds the `cargo-c` consumer and that the `runtime-deps` row is closed. It is not: on the host `-pvuDN --getbinpkg=n @world` the arm never fired (its `covered` fallback keeps it off for `openssl`; 2080 entries before and after), and the arm was withdrawn in the review; the row stays open as #744. What stays true is the checker half (weak-blocker note, 129 pytest passes) and the order finding: Portage's own plan on this host puts `openssl` at row 35 and `net-nds/openldap` and `sys-fs/cryptsetup` at rows 270 and 271 of 348. Check: `emerge -pvuDN --getbinpkg=n --color=n @world | grep -n 'openssl-4\|openldap\|cryptsetup'`.

**2026-11-12 - #684: `experiment-pre-sort-atoms` is retired; the experiment worked.** The question it was built for (can the packages `@world` needs, and the best version of each slot, be listed without running the resolver) was answered yes, and its useful half now lives in the product: `portage-world` behind `mrg --check-world` and `mrg --plan-world` (#691-#693). The crate, its binary, its test and the hidden `portuale __aux-metadata` entry (its only caller) are deleted; the libraries it caused (`portage_repo::depcache_aux_metadata`, `installed_deps_changed`, `needed_elf`, `preserved_libs`) stay because the product reads them. The experiment's own findings stay recorded in the #684 entry and in `LLM/evidence/merge-gate-backlog-684-experiment-pre-sort-atoms.md` (history, not repointed). Check: `grep -rn 'pre-sort-atoms' Cargo.toml crates` finds nothing; `cargo test --release --workspace` (3506 passed, 0 failed, after `cargo build --release`, which several `portuale` tests need). Oracle: the charter; no Portage comparison, nothing user-visible changes (`mrg --plan-world` messages now say `portage-world:` instead of `experiment-pre-sort-atoms:` in the rare set-not-found line).

**2026-11-13 - #739, #742: the fast plan names the newest slot of a slotless atom; #743: a build dependency on an `||` group is ordered after the changed branch.** Plan modes (`mrg --plan-world`, including `=emptytree`) narrow an atom without a slot to its best visible slot even when an older slot is installed (check mode keeps the installed-first narrowing, so `--check-world` output is byte-identical); the same rule settles #742, where `emptytree` listed both installed slots while the resolver builds one. Live on this host: `world-crosscheck.py` before had `resolver-only app-emulation/wine-staging:11.21` (installed `:11.20`), after it is gone; `fast-only` gains `dev-lang/rust-bin:1.99.0` and `media-libs/gexiv2:0.16`, both of which the resolver merges cleanly when asked directly, so no constraint is broken and property 3 supports listing them. For #743 the `||` resolves to the changed branch (installed `cat/pkg` beats available, ties go to the first), so the `virtual -> provider` edge exists and the old order came from cutting the dependency cycle at the back edge; `depend_order` now cuts a cycle at its first runtime-only edge, keeping every build-time edge. Live: the host `--plan-world --sort depend` plan has the same 249 rows with 0 checker findings before and after (25 runtime cuts through kept `systemd`/`perl`/`python`, 21 head rows re-serialized provider-first). Check: `cargo test --release -p portage-world narrow` (`plan_mode_takes_the_best_slot_only_even_when_an_older_one_is_installed`), `cargo test --release -p portuale plan_world` (`a_bare_atom_with_an_installed_older_slot_lists_the_newest_slot_as_new`, `emptytree_lists_one_slot_of_a_bare_atom`), `cargo test --release -p portage-world order` (`a_cycle_is_cut_on_a_runtime_edge_first`, red before the cut logic, green after), and in pmtest `python3 -m pytest pytests-contract-suite/test_plan_world.py -q` (the 4 fixture rows do not move). Oracle: charter properties 3 (#739/#742) and 2 (#743) through `health_checker.py`; Portage's output is a comparison, not the expected value. Residue filed as #745 (the checker still fails a genuinely unserializable runtime cycle that no static order satisfies).

**2026-11-13 - #741, #744: a kept package whose `:=` binding is stale is rebuilt, in the plan and in the resolver.** Charter property 1 (a `:=` binding naming a gone sub-slot leaves the dependency unmatched; PMS `dependencies.tex`, `sec:slot-dep`) plus property 5 (each unrepaired binding named once with its atom and reason). The fast plan judges staleness against the *final* provider version -- the chosen one when the plan changes the provider's slot, else the installed VDB version -- so a binding stale before the plan still repairs; the resolver gains the same rule as a third scan arm (`stale_pin_for_consumer`). Live on this host (`emerge -pvuDN --getbinpkg=n @world`, a source build): `mrg --plan-world | grep -c '   R    ]'` goes 10 -> 30 (every added row a kept go consumer: `app-admin/helm-4.2.4`, `app-admin/mongo-tools-100.9.4` and 18 more; `terraform`, `runc`, `kubelogin` were ordinary upgrades already), kept 1925 -> 1905, `mrg --check-world` byte-identical. The resolver plans the same 20 (19 new `reinstall` rows plus `gocryptfs`, already one) and newly upgrades `dev-util/cargo-c-0.10.25 -> 0.10.26` at merge order 2070 (not a reinstall row: the forced reinstall resolves to the best visible version; the binding is repaired either way). The `health_checker.py` `runtime-deps` row for `cargo-c` is gone (findings 925 -> 925, plus one new `build-order` row for `skopeo` (`DEPEND >=app-crypt/gpgme-1.5.5:= is not usable yet: RDEPEND of net-libs/ngtcp2-1.25.0 is met only by net-libs/ngtcp2-1.26.0, merged later (#1048 > #897)): a late-rebuild ordering the checker reports by design (the documented #737 limitation, health_checker.py:698-706 -- a need met only by a later merge is a checker limitation, not a plan defect). The unmet atom is a *runtime* need of the intermediate ngtcp2, not a build-time need of skopeo: skopeo's build-time inputs are all present via the installed ngtcp2-1.25.0 instance, and the final merged set holds 1.26.0, so properties 1 and 2 both hold). Refusals print as `plan-world: N stale slot-operator binding(s) not rebuilt: cat/pkg (<atom> not satisfied by <final version>)` and ride `--json` as `stale-bindings`, omitted when empty (none on this host). The arm reads runtime keys always and build-time keys for a walked consumer when builds can happen (`walked && (with_bdeps || !usepkg)`); a same-version reinstall moves nothing (the unsatisfied-oneshot oracle pins the bare row); under `--emptytree` it stays out (Portage files no slot-operator rebuild there). Only a genuine version change earns the `causing rebuilds` pair, and only when the consumer's tree still names the provider -- a rebuild re-records the live deps, so a dropped dep has nothing stale to repair. Check: `cargo test --release -p portage-world rebuild` (new `a_kept_package_with_a_stale_binding_is_rebuilt`, `a_rebuild_that_would_hold_back_a_changed_provider_is_refused`, `a_consumer_with_no_visible_ebuild_is_not_rebuilt`, updated `a_sub_slot_change_rebuilds_the_slot_operator_consumers_only`), `cargo test --release -p portuale plan_world` (`a_stale_binding_the_plan_cannot_repair_is_named`), `cargo test --release -p portage-repo tests::rebuild_scan` (new stale-pin tests incl. the reinstall-is-no-move and emptytree-out shapes, the walked-but-unscoped masso carve-out) and the four p698 tests unchanged; in pmtest the with_bdeps matrix, the unsatisfied-oneshot, the missed-update and the #254 oracles (the last keeps its rebuild but prints no block), plus the `revdepslotconsumer` pin whose tree names no dep (upgrade only). Suite: `scripts/pytest-parallel.sh` 4937 passed, 2 skipped, 2 xfailed, 0 failed (plus the self-test drift line the corpus mechanism always prints). Beds: `l0-health.sh` exit 0 with findings identical to the same-day baseline (122 plans, 113 checked, 0 with a failure portuale introduced; 268 findings before and after, zero added, zero removed); `l0-resolver.sh` exit 0, UNEXPLAINED 0 over 120 probes, with the `l0-737-openssl-world-late-reinstall-order` allowlist entry now matching nothing (filed as #747). Oracle: the charter (Portage is compared, never followed); the #737 review-correction stands (the kept-orphan arm stays withdrawn). Follow-up review fixes, same branch: the fast plan only rebuilds when the chosen tree ebuild still names the provider (a rebuild re-records the live deps); the resolver considers every stale provider of a consumer instead of stopping at the first; `world-crosscheck.py` reports unrepaired bindings as `[note] fast-stale-binding-unrepaired` (with a unit test).

**2026-11-14 - #740: the fast plan takes the `||` arm that admits the newest version (plan `02.740`).** Charter property 3 (each package ends at the best visible version every constraint allows): `branch_preference` in plan mode (`Options::rebuilds`, the same flag as #739's `narrow_slotless`) ranks a branch every non-blocker atom of which the best visible candidate of its slot matches above a merely installed one — the package's best visible when the atom names no slot, the best visible in that named main slot when it does — with the installed bit as the tie-break (new `AltPreference::BestVisibleAvailable` / `BestVisibleInstalled`, top of the derived `Ord`, selectable in the first pass; check mode keeps today's order, so `mrg --check-world --json` is byte-identical). Live on this host: `mrg --plan-world` upgrades `dev-libs/openssl` 3.6.5 -> 4.1.0 and lists `dev-libs/openssl-compat:3` as new (before: kept 3.6.5, no compat row); the `world-crosscheck.py` resolver-only rows for both are gone and `resolver-only-reinstall` drops 101 -> 26 (the 71 openssl-naming slot-operator rows plus 4 `llvm_slot_18` USE rows become fast reinstalls; the 25 USE and 5 unexplained slot-operator rows stay, the 5 filed as #748). The fast plan also upgrades `app-crypt/sbsigntools` and `sys-devel/bpf-toolchain` (both were resolver-only upgrades): rebuilt `efitools`/`systemd` now follow their build-time edges, so the rows are the documented cascade of a rebuilt package, not arm churn. New `fast-only` rows, each property-supported: `dev-vcs/pkgcruft-git` reinstall (its recorded build-time `openssl:0/3=` binding repaired, the #741 rule for a walked consumer on a source build; the resolver leaves it kept) and `fast-stale-binding-unrepaired dev-util/cargo-c (dev-libs/openssl:0/3=)`: cargo-c records a sub-slot-3 pin with no visible ebuild to rebuild to (its tree ebuild now says bare `:=`), so the plan keeps 0.10.25, names the binding once, and the resolver's `cargo-c-0.10.26` upgrade row stays resolver-only (explained, no number: the package is unreachable from `@world` and its tree ebuild postdates the 11-13 capture). Unchanged from before: the two `fast-only` new-slot rows (`rust-bin:1.99.0`, `gexiv2:0.16`, property 3, both merge cleanly when asked) and the single `world-no-match` (`mime-types[nginx]`). Check: `cargo test --release -p portage-use-reduce best_visible` (`a_selectable_best_visible_alternative_beats_an_installed_one`, red as a missing variant), `cargo test --release -p portage-world branch` plus `… -p portage-world stale_installed_arm` and `… -p portage-world parallel_slot_arm` (the five new tests: `a_plan_prefers_the_branch_that_admits_the_best_version`, `the_same_branch_choice_in_check_mode_keeps_the_installed_one`, `a_best_visible_tie_prefers_the_installed_branch`, `a_stale_installed_arm_loses_to_a_best_visible_uninstalled_one`, `a_parallel_slot_arm_is_judged_against_its_own_slot`), `cargo test --release -p portuale plan_world` (`the_fast_plan_takes_the_newest_arm_of_a_disjunctive_dependency`), and in pmtest `test_740_the_plan_takes_the_newest_arm` on the committed `w740*` fixtures plus `scripts/pytest-parallel.sh` 4939 passed, 2 skipped, 2 xfailed. Beds: `l0-health.sh` 2026-11-14 vs the 2026-11-13 baseline finds the identical finding set (669 finding instances and 268 unique each side, zero added, zero removed; 122 plans, 113 checked, 0 with a failure portuale introduced), and default `l0-resolver.sh` reports UNEXPLAINED 0 over 120 probes with the identical explained-finding set (every portuale-side cell capture byte-identical; the Portage-side captures differ only in timing lines, the perl-cell extras only in display order). No churn beyond the rows above. Evidence: `LLM/evidence/02.740/` (before/after captures, the S0 requester dump, bed deltas). Oracle: charter property 3; the four `openssl-compat` consumers' ebuild `||` lines and kept `sudo`'s `openssl:=` as the mechanism's ground, never Portage's output.

**2026-11-14 - #745, #746: the fast plan cuts a cycle where it can still be built, and breaks an uncuttable one by building twice (charter 2/2a, plan `02.745-746-property-2a`).** A runtime edge out of a package the plan builds with still orders (PMS 8.1): `depend_order` computes the build-time-used set (targets of a build-kind edge, never propagated through `RDEPEND`; `virtual/*` targets excluded as a heuristic that keeps the perl/libcrypt rebuild cluster ordered, not as PMS soundness) and cuts the first runtime-only edge that is not build-time in fact, so the repaired provider comes first — on the bed's FAST plan `Locale-gettext` moved before `automake` and the automake `build-order` finding is gone, with `perl-5.44` still early and the plan fully checker-clean. A cycle with no cuttable edge duplicates its back-edge consumer (at most twice) right after the cycle's last member; `--json` marks only the second entry `"built_twice": 2`, the stderr summary counts unique slots, and `--sort alpha`/`resolver` still list each slot once. The checker excuses the first build's need when the identical cpv is merged again later with the need matched (`cycle-noted` naming the second order) and collapses an identical cpv before the one-slot check. Runnable: `cargo test --release -p portage-world order` (`a_runtime_edge_that_carries_a_build_time_need_is_not_cut`, `a_build_time_cycle_is_broken_by_rebuilding_the_consumer_once`), `cargo test --release -p portuale plan_world` (`a_cycle_through_a_kept_package_orders_the_repaired_provider_first`, `an_all_build_time_cycle_gets_a_second_row`), and in pmtest `python3 -m pytest pytests-contract-suite/test_health_checker.py -q` (the `test_745_*` quintet, plus the `drop_second_build` mutant in `health-mutants.py`). Residues: #749 for the resolver (`emerge`) half of 2a, #751 for a kept virtual whose installed provider is broken (ordered early by the alias rule instead of waiting for its rebuild).

**2026-11-14 - #745: the fast plan verifies its own cut with a usability closure and rebuilds the first package an unmet need chain leaves behind (phase 2 of plan `02.745-746-property-2a`).** Charter 2a, planner side: after the cut order exists, `close_usability_gaps` walks it in merge order and duplicates the first package whose build-time need chain is unmet, at the first later position where the closure holds (mirroring the checker's `_Moment.gap`: build needs must be usable via their `RDEPEND` closure; a cycle back counts as usable; a kept provider's unmet need is pre-existing, not the plan's). The #745 shape now orders `[prov, virt, user, user]`, the checker notes the first `user` build once and reports nothing else — the duplicate-free plan still fails, so the fix is provably planner-side. Determinism: first in merge order, name-ordered edges, at most twice per slot. Host `@world`: 8 second builds, all §2.2 breakers (§8 adds none there — verified by running the host plan with the closure stubbed to identity: identical 8 slots; the checker stays at 60 `build-order` + 1 pre-existing failure). Check: `cargo test --release -p portage-world usability` (3), `cargo test --release -p portuale plan_world` (`a_usability_closure_left_open_by_the_cut_gets_a_second_build`), pmtest `test_745_duplicate_free_mixed_cycle_still_fails`. Residues #749/#751 unchanged; no new backlog numbers filed.

**2026-11-14 - #738: the `@world` binary failure closed as a #741/#744 consequence, and the conflict block names its parents and calls a binary a binary.** Charter properties 1 (the stale `:=` binding repairs instead of conflicting) and 5 (no bare `pulled in by`, no `ebuild` label on a `[binary ...]` row). The S0 re-baseline on the `backlog/738-binpkg-slot-conflict` branch exits 0 both ways (`-pvuDN --color=n --json @world`: 1992 entries, no `slot_conflicts`, openssl 3.6.5 -> 4.1.0 plus new `openssl-compat:3`, ffmpeg 8.1.3 kept with no second slot-0 entry, `cargo-c` 0.10.25 -> 0.10.26; `--getbinpkg=n`: 2081 entries, exit 0); the 15 duplicate `(cat,pkg,slot)` keys are all `already_installed` at different versions with `slot: null`. The §2/§5 binpkg rule from the plan was deliberately not built (STOP rule). The plan-level pin is `stale_pin_stale_bound_consumer_rebuilds_with_one_entry_per_slot` (`crates/portage-repo/src/tests/rebuild_scan.rs`, pmtest fixtures `dev-libs/w738prov`, `dev-libs/w738cons`): provider `Upgrade 3 -> 4`, consumer `Reinstall` with `slot_operator_rebuild: true` and the `abi_rebuilds` pair, one merge-bound entry per slot, no conflict. The rebuild re-resolves through the pool (from the binary here -- `--binpkg-changed-deps` strips `:slot/sub=` on both sides exactly like Portage's `strip_slots` in `_changed_deps`, so a sub-slot-only drift never forces the ebuild in either implementation). Both message defects reproduced cheaply on the current tree and are fixed in `show_conflict_instance`: two versioned atoms used to render a bare `pulled in by` (Portage shows `{atom} (Argument)` whenever the argument carries a version/slot/USE reason), and a binary instance used to read `ebuild scheduled for merge` (now read from its own merge row). Runnable: the S0 pair above, plus `=dev-libs/slotconflicttarget-1.0 =dev-libs/slotconflicttarget-2.0` (both `(Argument)` lines, exit 1) and `--usepkg =dev-libs/binpkgrmpkg-1.0 =dev-libs/binpkgrmpkg-2.0` (`binary scheduled for merge` on the 2.0 instance, exit 1). Check: the Rust test, and in pmtest the two new slot-conflict tests plus their CASES rows (`test_slot_conflict_two_versioned_atoms_name_their_argument_parents`, `test_slot_conflict_binary_instance_reads_binary_scheduled_for_merge`). Evidence: `LLM/evidence/2026-11-14-738/`. Residue: binary conflict *parent* labels still read `ebuild` (#752).

**2026-11-14 - #747: the dead bed allowlist entry is deleted, bed-proved before and after; #748: five unmoved-provider reinstalls traced to the installed-parent probe and removed (Branch B, plan `02.747-748-bed-divergences`).** #747 is pure hygiene, honestly: the L0 resolver bed's own report lists `l0-737-openssl-world-late-reinstall-order` under "allowlist entries that matched nothing" (before run `l0-20261114T093531Z`, probes 120, clean 91, `UNEXPLAINED: 0`; the `_world` cell's single order finding attributes to `l0-order-only-health-clean-558`), so the 33-line yaml block is deleted and the `test_health_checker.py` #737(3) docstring reworded to past tense; the after run (`l0-20261114T094245Z`) is `UNEXPLAINED: 0` with the id nowhere and the unused list 3 -> 2 — a returning shape stays explained by #558, the bed grades no fewer silent passes. #748: the five `slot_operator_rebuild` reinstalls no plan moves a provider for (`media-plugins/gst-plugins-libav:1.0`, `kde-frameworks/kfilemetadata:6`, `dev-qt/qtmultimedia:6`, `kde-plasma/kpipewire:6`, `media-libs/gegl:0.4`, each recording `ffmpeg:0/60.62.62=` with installed and final ffmpeg both at `0/60.62.62`) are filed by none of the four scan arms — a 2559-line instrumented S0 run names none of them — but once per consumer per pass by the installed-parent update probe with child `media-video/ffmpeg` (`SLOTOP-ARM arm=installed-parent`, `child_filed=false`; no `built-parent` line anywhere), a filer the plan's arm inventory missed and now records. Every recorded sub-slot matches the final provider versions (pipewire moves 1.6.9-r1 -> 1.6.11 at sub-slot `0.4` -> `0.4`, the rest kept) and no other property-1 repair applies, while the probe fired on the visible-but-unmerged `ffmpeg-9.0.2` (`0/61.63.63`) through same-version "replacements" (e.g. installed `qtmultimedia-6.11.3`, whose only newer tree instance `6.12.0` is package.masked) — the retry reinstalls the identical version and repairs no binding, so Branch B: the probe's replacements are now strictly newer than the installed parent (a same-version "replacement" re-binds nothing). Runnable: after the fix the host `emerge -pv --json --update --deep --newuse --getbinpkg=n @world` lists all five `already_installed` with the other 2076 rows byte-identical as a set; the fast plan (which kept all five with satisfied bindings) now agrees, so no residue. Check: `cargo test --release -p portage-repo tests_p491` (new `p491_pass0_seed_stays_quiet_when_no_replacement_is_newer`, red before the gate — it filed `p491con` — green after; 8/8) plus the full `-p portage-repo` suite (1474 passed, 0 failed) and the four `tests_p698` guards unchanged, `cargo fmt --check` and `cargo clippy --release --all-targets` zero warnings, workspace `cargo test --release` green, `scripts/pytest-parallel.sh` 4950 passed with no corpus drift, and the final L0 resolver bed (`l0-20261114T103345Z`, rc 0, `UNEXPLAINED: 0`, finding set identical to the S1 after-run modulo the known cosmetic `[extra]` display order). Oracle: charter property 1 (the final state holds with or without the reinstalls); Portage is compared, never followed. Evidence: `LLM/evidence/02.747/`. Residue: none filed (the newer-but-refused-replacement hole is unobserved and has no fixture).

**2026-11-14 - #751: the kept-virtual cut hole is theoretical — pinned, not fixed (verdict A, Path A, plan `02.751-kept-virtual-cut`).** Charter property 2 plus PMS 8.1. The plan's literal R/B/R probe could not reach the exclusion (first capture: the cut lands on `(prov,user)`, first cuttable edge in cycle order, both variants clean-but-excused — NEEDS_CONTEXT, kept in `LLM/evidence/02.751/` as the amendment's rationale). The authorised amendment makes `prov` build-time-used (`w751base-2` gains `BDEPEND w751prov`): the cut moves onto the virtual's provider edge (`Rebuild prov` over the `base <-> prov` pair, then `BackEdge virt -> prov`; the `dev-libs/`-middle control instead rebuilds its middle, cutting nothing), rows `[user-1 N, user-1 N, prov-2 U, base-2 U, prov-2 U]` with the virtual kept, and the checker reports 0 non-`pre_existing` failures and 0 notes on both variants — the consumer builds while the installed provider copy is still usable (base upgrades after it), so the broken-at-build-time shape is unexhibited. Runnable: `AMEND=1 mkprobe.sh` in `LLM/evidence/02.751/` rebuilds the tree, then `mrg --plan-world --sort depend` / `--json` plus `health_checker.py --vdb`. Check: `cargo test --release -p portage-world the_virtual_provider_edge_is_the_only_cuttable_edge` (`is_cuttable_runtime_edge` false for `(prov,user)`, true for `(virt,prov)`; `runtime_cut` gives `Rebuild` then `BackEdge`) and `cargo test --release -p portuale plan_world` (`a_kept_virtual_with_a_stale_provider_keeps_todays_cut_and_order`: exact rows with both `built_twice` pairs locked in place, virtual kept, `assert_no_build_order` clean). No product code changed (order/display untouched — beds and the glibc+bash gate N/A, the probe capture stands in their place); the R2 residue is moot (the unit test is the `virtual/`-category pin). Oracle: the charter and the PMS; Portage not consulted.

**2026-11-14 - #752: a conflict parent that merges from a binary reads `binary scheduled for merge`.** Charter property 5 (a message that mislabels the package pulling the conflict misleads about what to rebuild or exclude): the `binslottarget:0` conflict's 2.0-instance parent `dev-libs/binslotconnew-1.0` merges `[binary N]` under `--usepkg` but the block called it `ebuild scheduled for merge`; the ebuild-only `binslotconold-1.0` parent on the 1.0 instance is the mixed-block control. Runnable: `portuale emerge --pretend --usepkg --color=n dev-libs/binslotgroup` (exit 1; before: both parents `ebuild ...`; after: the pool-backed consumer reads `(dev-libs/binslotconnew-1.0:0/0::testrepo, binary scheduled for merge)`, the source-resolved consumer still `ebuild scheduled for merge`). The kind is filled at the finish-time build sites from the puller `(category, package, version)` tuples against the settled entries -- mid-pass default, refile plus singleton passthrough (same `MergeSameSlotConflictsArgs.entries`), residual merge parents, and the replay rebuild reading the parent entry's own source -- never parsed out of `parent_cpv`; Portage's `str(Package)` shape is the hint, never the oracle. Check: `cargo test --release -p portage-repo slot_conflict_parent_carries_binary_source` (red as `Ebuild` with the lookup neutered, green after) and in pmtest the `binslotgroup` CASES row plus `test_slot_conflict_binary_parent_reads_binary_scheduled_for_merge` (a renderer printing one label for every parent fails either assertion). Evidence: `LLM/evidence/2026-11-14-752/` (S0 capture with `--json` sources, pre/post runs).

**2026-11-14 - #749: the second build is removed — a genuine build cycle is reported, never built twice (plan `02.749-resolver-2a`).** Owner ruling (2026-11-14): *"option 1 — the literal charter. A build dependency must be installed before the build; its runtime dependencies need only be present by the end."* The transitive usability closure made the #745 `[prov, virt, user]` shape look unserializable; with the charter-literal checker it passes with one build each and no finding — which supersedes the 02.745 paragraphs above wherever they claim a duplicate (those paragraphs are history and stand unedited). What went, both sides: the planner's `close_usability_gaps` closure and the `CycleCut::Rebuild` breaker (`struct Row`/`enum Pass` and `built_twice` with them), and the checker's `_unusable`/`_second_build`/`_Moment.gap`/`_components` excuse plus the identical-cpv collapse — the strictness that needed the duplicate, and the duplicate, both gone. What stays: the cut rule (a runtime-only edge out of a package the plan builds with still orders, PMS 8.1), the genuine-cycle failure (a build need met only by a later merge is always `build-order` — merge-it-first, or, when the later merge's build closure reaches back through build-only edges, `no order satisfies this build cycle (...; see backlog #753)`), and the report line `plan-world: build cycle with no serial order: a -> b -> a (...)` with rc 0 (the checker's independent `build-order` on the same `--json` is the gate's other half; no pointer rides `--json`). The owner's USE-conditional pair (`pkgnew`/`otherpkg`, both flags default-on) pins the genuine cycle end to end: single rows plus the exact stderr line and rc 0 in Rust, the `build-order` failure with the cycle message in the checker unit test. Property 2a is rewritten to the literal rule in the same commit (report, don't paper over; the bootstrap is the one recognised rebuild, residue #753, owner-filed). Accepted trade, in the `check_order` docstring and the commit: a build that *executes* a tool whose runtime dep is absent is no longer caught. Check: `cargo test --release -p portage-world order` (the walk orders once, `build_time_cycles` pins the pair), `cargo test --release -p portuale plan_world` (`a_genuine_build_cycle_orders_each_slot_once_and_is_reported`, `a_runtime_cycle_needs_no_second_build`, the rewritten #751 pin), and in pmtest `python3 -m pytest pytests-contract-suite/test_health_checker.py -q` (`test_genuine_build_time_cycle_fails`, `test_use_conditional_build_cycle_fails`, `test_identical_cpv_twice_in_one_slot_fails`, the four rewritten literal-boundary tests). No resolver output change (its single-build order was already right); no CASES entry for the genuine cycle (a designed-failure shape stays out of the green suite). Oracle: charter properties 1, 2 and 2a as the owner now reads them; Portage never implemented 2a, so no Portage capture is owed or claimed.

**2026-11-14 - #754: the parallel-only suite flake was a flickering vdb lockfile, filtered in the harness, not worked around.** Charter property: none of the five directly — the oracle is the suite's own determinism rule (a gate must mean what it says). Mechanism (H1, diagnosis-first S0): every `emerge`, even `-p`, runs `global_updates_force` (`pretend/mod.rs:272-283`) and takes the vdb lock (`global_updates/mod.rs:398-418`), creating `var/db/.pkg.portage_lockfile` for the hold and unlinking on release; under `pytest -n8` some worker is almost always inside such an `emerge` against shared `FIXTURES`, so the mutant harness's two `copy_tree` calls land on opposite sides. S0 hammer (`emerge -p` x200 vs a scratch tree, `check()`'s exact env): 1/50 `+ var/db/.pkg.portage_lockfile`, then 2/100 `-`, 0/50 with the hammer stopped, nothing persists (H3 ruled out; the check path is read-only, writes only under `#[cfg(test)]`). The pre-fix load run showed the second symptom of the same file: `copytree` crashing (`shutil.Error`) when the lock vanished mid-copy — which is why the fix filters at copy time too, not only in `snapshot()`. Fix (`differential-test-bed/compare/check-world-mutants.py`, pmtest `fb9259d`): `is_volatile_name` shaped like `vdb_rw.rs:44-52` (ports Portage `locks.py` `lockfile`/`unlockfile`, `unlinkfile=1`), skipped by `snapshot()` and by `copy_tree()` via `ignore=`; the residual (a lockfile in both snapshots stays invisible) is stated in the docstring. Pin: `test_volatile_lock_names_are_not_tree_content` (hermetic `tmp_path` trees, both lock names plus one real change, plus the `copy_tree` skip; red-first verified by stashing the fix, green after). Gates: pre-fix load 1 failed / 4950 passed; post-fix 2x 4952 passed, 0 failed, no corpus drift — so the flake reproduces 0/N runs under the standing suite after the fix. No product code, no fixture changes.

**2026-11-14 - #753: a real build-time cycle bootstraps with a reduced-USE first build (charter 2a, plan `02.753-bootstrap-2a`).** The owner's USE-conditional pair now serializes instead of failing: `USE="-useboh" otherpkg` (temporary), then `pkgnew`, then `otherpkg` with the declared USE (definitive) — at most 3 rebuilds, the survivor equal to a normal build, the user told (charter properties 2a and 5). The selection rule (`bootstrap_reduction` in the `portage-use-reduce` leaf, reported cycle order × sorted guard flags, shared by the resolver and the fast plan so they agree by construction) picks `(otherpkg, useboh)` on the owner's pair and returns `None` on unconditional cycles; `boot_closure_reaches_member` refuses a reduced build that still needs the other package (no second resolve), and longer loops stay reported when they would need more than 3 affected rows. Both emitters synthesize the boot row **after** the sort (never fed into it): the resolver clones the definitive `GraphEntry` variant-for-variant (same version, reduced USE displays, reduced `deps` closure, re-pointed `dep_input`) and re-runs the cycle report over the reduced edge set (`--buildpkgonly` refuses outright); the fast plan inserts the boot pass over the same `SlotSet` with the USE override. Boot rows carry `"bootstrap": true` + `"reduced_use": ["-useboh"]` in `--json` and a `(bootstrap: USE="-useboh" temporary — will be rebuilt with the declared USE)` text suffix; acyclic plans are byte-identical (pinned twice). The checker accepts only the complete pair (same version, boot USE + reduced flags = final USE, same sub-slot bindings); an orphan boot row, an empty delta, two marked rows, or a final-row USE mismatch all fail as `slot`, and unmarked duplicates still fail as the #749 `slot`. This supersedes the #749 paragraph above only where it claims the genuine cycle fails: single-reduction shapes now succeed; everything else still reports. Runnable: `cargo test --release -p portage-use-reduce bootstrap` (7, incl. the #506 per-occurrence guard pin), `cargo test --release -p portage-repo --lib tests::bootstrap` (5: exact 3-row sequence, survivor-vs-guard-off-reference equality, both refusals, buildpkgonly), `cargo test --release -p portuale plan_world` (24, incl. the rewritten 3-row genuine-cycle test and the resolver/fast-plan agreement test) and `cargo test --release -p portuale bootstrap` (the JSON/text renderer pins), plus in pmtest `python3 -m pytest pytests-contract-suite/test_health_checker.py -q` (141, incl. the six `test_bootstrap_*` pins) and the `#753` CASES row with `test_bootstrap_pair_pins_three_row_output`. Residue reported to the owner (no numbers filed): the resolver's cycle member order follows its argv-seeded insertion walk, so reversed argv would pick the mirrored single-flag reduction (still valid, still agreed row-for-row); the `test?`-gated cycles bootstrap like any other single-flag shape (no carve-out — inventing one would violate the STOP-0 rule). Oracle: charter 2a/5, PMS dependency semantics, and the owner's sequence; Portage implements no bootstrap, so no Portage capture is owed or claimed anywhere. Evidence: `LLM/evidence/02.753/`.

**2026-11-15 - #753 review fixes (C1/C2 critical, I1/I2/m1-m5; branch `backlog/753-bootstrap-2a`, no push, no merge, no bless).** The owner's two real-merge defects, both proven against the `dev-libs/w753*` fixtures. C1 — the parallel scheduler collapsed same-cp rows to the last index, so the middle waited on the definitive while the definitive waited on the middle and `--jobs>=2` stranded after 1 of 3 rows with rc 0. Same-cp wait edges now narrow to the peer the placement invariant guarantees, and only for cps carrying a bootstrap-marked row (latest same-cp instance before the owner; the owner's own `deps` must name the dep). Every other cp keeps the old last-index mapping bit for bit — multi-slot rows never narrow — so a non-bootstrap same-cp plan cannot change order by construction. C2 — the boot build executed with the full declared USE: `entry_phase_env_tail` recomputed USE from the candidate's full effective set and only the no-config legacy path read the reduced display. The reduced flag is now subtracted from the enabled set when `entry.bootstrap` is set. Regression cover: `bootstrap_boot_row_alone_merges_with_the_reduced_use` (boot-only ROOT: marker and VDB USE lack `useboh`, keep `useblah`) and `bootstrap_three_row_plan_merges_fully_with_the_declared_survivor` (full plan at -j1 AND -j2: all rows land, definitive marker/VDB full). Both pins fail with their fix neutered (boot marker missing / -j2 strand) and pass with it; the scheduler suite (23) stays green. I1 — the checker never inspected the boot row's reduced deps: `_bootstrap_pair_violation` now requires the boot row's evaluated build-time atom set to be a strict subset of the final row's, with a negative pin (an extra `keeper` need under reduced USE still fails as `slot` while `check_order` stays silent). I2 — member order is name-sorted inside `bootstrap_reduction`, so reversed argv picks the same reduction (reversed-argv agreement pin; this supersedes the #753 paragraph's residue note above that claimed a mirrored pick). m1 — corpus disclosure corrected: the drift is 63 entries (7 shapes x 9 flag variants; the S2 draft said 64), of which 18 are the DEPEND-gated `fucyclea`/`fucycleb` sibling shape, now pinned (CASES row + exact-output test for both entry points) — reviewed, never blessed. m2 — the boot row clones blockers as filed under the declared USE (one line in `boot_row`; no fixture conditions a blocker on the reduced flag). m3 — the USE-gated self-loop is documented as an ordinary one-member cycle, pinned. m4 — `_bootstrap_plan`'s boot row carries its own `BDEPEND` string (grounded in `--pretend --verbose --json`). m5 — no flakes in this re-gate (logs below; nothing to name). The boot marker cannot be asserted after the full plan (same-PF reinstall unmerge deletes it — hence the boot-alone C2 pin); the L1 bed cannot exercise a bootstrap shape (Portage cannot build the set), so the new real-merge tests are the bootstrapping-shape merge gate and the L1 glibc+bash runs cover the general merge path. Runnable: `cargo test --release -p portage-use-reduce bootstrap` (8), `cargo test --release -p portage-repo --lib tests::bootstrap` (6), `cargo test --release -p portuale plan_world` (incl. the extended agreement test), `cargo test --release -p portuale --bin portuale emerge_build::tests::bootstrap_merge` (2) and `...::entry_env::boot_build_env_lacks_the_reduced_flag`, plus in pmtest `python3 -m pytest pytests-contract-suite/test_health_checker.py -q` (142). Gates: `cargo fmt --check`, `cargo clippy --release --all-targets` zero warnings, workspace `cargo test --release` green (3543 passed, 0 failed; `/tmp/opencode/p753/workspace-regate2.log`), contract suite 4960 passed, 2 skipped, 2 xfailed (`/tmp/opencode/p753/pmtest-suite.log`); the STRICT corpus subset fails only on the 63 reviewed-but-unblessed drift entries (bless is the owner's call).

**2026-11-15 - the combined gate read a correct product as broken because a test judged the vdb IPC socket by `$TMPDIR`'s length instead of its own.** Not a slice: a false red found while gating #753 on `opencode`. `redb_merge_phases_query_the_parent_over_the_pipe` asserts where `PORTUALE_VDB_IPC` points — under `$TMPDIR` when the path fits `sockaddr_un.sun_path`, else `/tmp` — but chose the expected case with `$TMPDIR.len() <= 55`, true only for a `/tmp` TMPDIR. With `TMPDIR=/var/tmp` the parent is 60 bytes, the test expected `/tmp`, and the product's correct socket path (107 bytes, exactly `vdb_ipc::MAX_SOCKET_PATH`) failed an assertion about itself. The check now states the rule instead of a proxy: absolute, at most 107 bytes, and a `/tmp` fallback only when even `/portuale-vdb-ipc-0-0/s` (24 bytes) would overflow — so a product that skipped a usable TMPDIR still fails. Runnable: `TMPDIR=/var/tmp cargo test --release -p portuale --bin portuale mrg::tests::redb_merge_phases_query_the_parent_over_the_pipe` (red before, green after; also green with no TMPDIR and with a 109-byte TMPDIR, which exercises the fallback). Oracle: `crates/portuale/src/vdb_ipc.rs` `MAX_SOCKET_PATH` — the product was never wrong here.

**2026-11-15 - #755: the `resolvo` solver backend is removed; `--solver=resolvo` is now an ordinary unknown value (plan `LLM/04.755-remove-resolvo.opus.md`).** Owner ruling (2026-11-14): *"resolvo never worked and carries complexity the project does not need"* — the value disappears, not kept behind a special rejection. `SolverKind::Resolvo`, `ResolvoResolver`/`resolve_resolvo` (`crates/portage-repo/src/solver_bridge.rs`, incl. the `s6_closure_skips_vdb_expansion_for_resolvo_order` pin on the deleted `false` path), the `resolvo` parse arm, the two CLI strings (`portage, pubgrub or resolvo` -> `portage or pubgrub`), the `mrg` choices, and the `resolvo`/`portage-atom-resolvo` pins are deleted; `Cargo.lock` loses 11 entries with zero version moves (the pair plus 9 orphans: `elsa`, `event-listener`, `parking`, `petgraph`, `fixedbitset`, and the second-order `foldhash 0.1.5`/`hashbrown 0.15.5`/`getrandom 0.3.4`/`r-efi 5.3.0`; `itertools` and `indexmap` survive). Runnable: `emerge --pretend --solver=sat` and `--solver=resolvo` both exit 2 with `emerge: --solver: "sat" is not "portage" or "pubgrub"`; `emerge --pretend --help` lists `portage (default) or pubgrub`. Collateral check: the 13-probe default/pubgrub fingerprint set is byte-identical before and after, and the suite per-test set moves only by the deleted `test_702` (its CUT-12 subject is moot). This closes #33 (the `install_order` cycle limit died with the backend) and keeps #702 DONE with one mootness sentence. Evidence: `LLM/evidence/04.755/`. Oracle: the owner's decision and the charter (a kept feature must serve a health property; this one served none); Portage has no `--solver=resolvo`, so no comparison is owed. Recorded after the merge: the corpus needed a bless for the 8 recorded outputs that named the value (`--help` stdout x5, the two `--solver` stderrs, one legacy stderr) — text-only, no `rc` moved, validated against a pristine copy and replayed green under `PORTUALE_CORPUS_STRICT=1`; and the parallel run's single failure was not noise but #757 (a second bare `copytree` of the shared vdb, the #754 lockfile race at a site #754 never covered), filed rather than waved through as a flake.

**2026-11-15 - #757: the fixture copy seam drops every volatile name, and a source-level pin refuses a new unfiltered copy.** Not a product slice: two runs the same day died in *setup* at two different tests, `shutil.Error` on `fixtures/var/db/.pkg.portage_lockfile` — the shared vdb's lock, created and unlinked around every `emerge` — and each test passes solo. #754 had fixed that shape in the mutant harness; the pytest suite still had four copies that take the vdb (or the whole ROOT) without `fixtures_copytree_ignore()`: three in `test_emerge_pretend_contract.py` (`test_skipped_update_block_names_every_installed_consumer`, `_698_root`, `test_715_the_provider_is_merged_before_the_holders_rebuilt_for_it`) and `test_health_checker.py:1230`. The predicate was also narrower than the class it claimed to fix — three literals — so it now mirrors the other two implementations (portuale's `vdb_rw.rs`, the bed's `is_volatile_name`): the lock, `*.portage_lockfile.hardlock-*`, `*-inode-test`, and the seeder's files. The other ~111 filtered callers are deliberately untouched: they are already right, and each edit could lose a site-specific `extra=("mtimedb")` or flip a `symlinks=` default. Pins in the new `pytests-contract-suite/test_fixture_copy.py`: the filter drops the whole shape and nothing else (a positive control fails a filter that drops everything), `extra=` composes, and a scan of the suite's own sources refuses a `var`/whole-ROOT copy without the filter — that last one is the real fix, because the failure mode is a *new* site written by someone who never saw this file. Red-first by stashing the fix: 2 of the 4 fail, and they are the two that matter. Check: `python3 -m pytest pytests-contract-suite/test_fixture_copy.py -q` (4 passed) and `scripts/pytest-parallel.sh` twice (4963 passed / 2 skipped / 2 xfailed each; 4967 nodes against 4963 before — exactly the added pin). Oracle: none owed — a harness fault that reads as a product failure violates the suite's determinism rule, not a charter property.

**2026-11-15 - #756: the space preflight sees inodes, and a basetemp on an inode-poor filesystem is refused before it runs.** A gate run with its basetemp under `/tmp` produced **182 errors and 2 failures**, all `OSError: [Errno 28] No space left on device`, on a tree that was green with the same suite under `/var/tmp` — `/tmp` here is a tmpfs of 1 048 576 inodes while 63 G were still free, and the preflight had said "ok" because it read `df -Pk` size only. Measured rather than assumed (`LLM/evidence/06.756/inode-demand.txt`): a complete run's basetemp holds **1 804 465** inodes for 4967 tests, and the 962 145 from the failing log is where that run died, not the demand — a difference worth recording because the first draft of the plan sized its guard against the wrong number. `check-work-space.sh` now prints an inode table and fails below a 200 000-inode sanity floor (an absolute floor, not a percentage: 50 % of `/tmp` is 524 288, below what one run needs, so a percentage would wave through the very failure it is meant to catch), and both tables name a filesystem that reports 0 instead of dividing by it. The run-size guard is `--require-inodes <path> [min]`, and the two entry points call it on the basetemp they will actually use: `pytest-parallel.sh` after argv-wins resolution and **before** its `rm -rf` (a refusal must not delete the tree it protects, and a missing basetemp is judged by its nearest existing ancestor), `gate.sh` right after `mktemp` and before the doc checks, removing only a directory it created. The floor is 2 500 000 free inodes, with `PMTEST_MIN_BASETEMP_INODES=<n>` as the documented way to lower it for a deliberate small run — two separate knobs, both visible. Pins: `pytests-contract-suite/test_harness_guards.py`, 13 cases driven through a `df` shim (8 for the guards, 5 for the malformed-override matrix), asserting exit code and message only; red-first 7 of the 8 guard cases with the tooling stashed, the eighth being the pre-existing byte behaviour. Check: `scripts/pytest-parallel.sh --basetemp=/tmp/x` refuses in one sentence; `PMTEST_BASETEMP=/var/tmp/… scripts/pytest-parallel.sh` runs (4976 passed, 2 skipped, 2 xfailed). Oracle: none owed — the suite's determinism rule, not a charter property.

**2026-11-15 - #758: `pair_check.sh` anchors its base at the branch's fork point, so a slice only inherits what the slice changed.** On a branch cut from the integration branch `opencode`, the checker defaulted to `merge-base HEAD main` — a range that includes everything `opencode` carries over `main`. With #753's merge-path change in that ancestry, a slice touching only `LLM/tools/` was asked for `LLM/evidence/merge-gate-<branch>.md` naming `sys-libs/glibc` and `app-shells/bash` (observed on #756), and the same range made the "quotes no pmtest short sha" warning fire on every older commit: a gate that over-reports on inherited history teaches its reader to skip its output, which is how a real finding gets missed later. The base is now the point where the branch left the integration branch: `PAIR_INTEGRATION`, else `opencode` when the repo has it (local ref first, then `origin/opencode`), else `main`. `--fork-point` is used only on a local ref and accepted only when it answers and is an ancestor of `HEAD` — measured behaviour, not caution: with only a remote-tracking ref (a fresh clone) it fails empty with `fatal: No such ref`, so falling back to `main` there would have reopened the defect in CI; plain `merge-base` can only widen the range, which over-reports, and never hides a slice's own commit. The script also prints one base line per repo with its anchor, because an invisible range is how this went three slices unnoticed. Nothing is weakened: a slice commit touching `crates/portuale/src/emerge_build/` still fails without the evidence file. Check: `sh LLM/tools/pair_check.sh` on this branch prints `anchor refs/heads/opencode` and `OK`, while `PAIR_INTEGRATION=main sh LLM/tools/pair_check.sh` reproduces the old failure (`LLM/evidence/06.758/before-after.txt`); pins in `LLM/tools/test_pair_check.py` (4 new cases, red-first 2 of 4). Oracle: n/a — gate tooling; the defect and its fix are both demonstrated on this repository.

**#759-#763 (review fixes on `review/opencode-fixes`, 2026-11-15).** The charter 2a bootstrap never drops a forced flag, the resume marker survives until the definitive build lands, and the resolver names the stale bindings it will not repair. Live-verified: `cargo test --release -p portage-repo bootstrap` runs 15 tests, 15 passed, among them `a_forced_flag_is_skipped_for_the_next_candidate` (a forced flag is never picked as the reduced flag; the next candidate is taken). `cargo test --release -p portuale boot_mark` runs 2 passed (`a_boot_mark_is_one_nested_key_inside_resume`, `the_boot_mark_stays_until_the_definitive_row_merges`), and `cargo test --release -p portuale a_resumed_boot_row` runs 1 passed (`a_resumed_boot_row_keeps_its_marker_and_runs_with_the_reduced_use`: a resumed boot row keeps its marker and still builds with the reduced USE). The merge-path gate for the branch is in `LLM/evidence/merge-gate-review-opencode-fixes.md` (glibc and bash merged, 2/2, payload diffs 0). Oracle: n/a for these unit pins; the bed runs compared against Portage 3.0.83.

**2026-11-16 - #767: a constant parameter is deleted safely only against a before/after output fingerprint.** `LazyRepo::build_relaxed` took a `seeds_first: bool` that every caller passed as `true` since #755; the compiler cannot show that the `false` arm was dead, so the deletion was checked by fingerprint: `sh LLM/evidence/02.767/probe.sh out.txt` (ROOT and PORTAGE_CONFIGROOT on a frozen `cp -a` of the pmtest fixtures, argv0 `emerge`) hashes stdout and stderr of 18 `emerge --pretend` runs plus 5 pubgrub runs with `PORTUALE_PG_TRACE=1`, and counts the `pg-closure ... expanded` and `... shallow` lines so an empty trace cannot pass. `diff LLM/evidence/02.767/before/probe-fingerprints.txt LLM/evidence/02.767/after/probe-fingerprints.txt` is empty (for example `--update --deep dev-libs/pg34-gapp` traces 64 expanded and 172 shallow closure lines on both sides). Only `--solver=pubgrub` reaches the function; a default-solver probe would pass whatever the change did. The L0 bed in `L0_PORTUALE_OPTS=--solver=pubgrub` mode agrees: same unexplained set (empty) and byte-identical per-probe portuale outputs.

**2026-11-16 - #765: `--solver=pubgrub` names the stale slot-operator bindings the default solver names.** The pubgrub bridge ran the slot-operator scan after every solve and dropped its refusals, so a consumer whose recorded `=dev-libs/p569prov-5.42*` forbids the new provider stayed stale in silence under that solver only (charter property 5). Live: `F=$PWD/../pmtest/fixtures; ROOT=$F PORTAGE_CONFIGROOT=$F PORTAGE_RUNNING_ROOT=$F DISTDIR=$F/distfiles bash -c 'exec -a emerge target/release/portuale --pretend --update --solver=pubgrub dev-libs/p569prov' | tail -5` prints the five NOTE lines (`NOTE: One or more installed packages keep a stale slot-operator binding that was not rebuilt:`, then `dev-libs/p569virt-1: its dependency =dev-libs/p569prov-5.42* is not satisfied by dev-libs/p569prov-5.44`, then the "Rebuild them once ..." line); before the change the same command printed only the `[ebuild U ] dev-libs/p569prov-5.44 [5.42]` row (`LLM/evidence/02.765/before/probes.txt`). `python3 -I LLM/evidence/02.765/compare.py LLM/evidence/02.765/before/probes.txt LLM/evidence/02.765/after/probes.txt` shows 11 of 79 outputs changed, all on the pubgrub side and each equal to what the default solver already printed. A solver-specific gap is only visible when the probe names the solver: the default solver never reaches `solver_bridge.rs`. Oracle: the #761 pin and the charter; Portage's depgraph only models the scan.

**2026-11-16 - #766: the fast plan and the resolver judge stale slot-operator bindings by one PMS rule in two places, and a test now pins where they agree and where they do not.** `mrg --plan-world` and `emerge --pretend -uDN @world` both ask whether a `:=` dependency recorded on an old sub-slot breaks once the provider moves (PMS `sec:slot-dep`). The owner kept two implementations (a shared rule would force user-visible text choices) and no product code changed beyond comments. Live: `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_plan_world.py -k 766 -q` prints `19 passed` (eight agreement parameters, ten exact difference pins, one self-test of the comparison); `bash LLM/evidence/02.766/mkroots.sh <frozen copy of ../pmtest/fixtures> /var/tmp/766roots` builds the roots. On root `prov` (world plus `dev-libs/p569prov`, an installed `p569virt-1` recorded on `:0/5.42=`) both plans name the consumer `dev-libs/p569virt`, but the fast plan prints `plan-world: 1 stale slot-operator binding(s) not rebuilt: dev-libs/p569virt (dev-libs/p569prov:0/5.42=, no visible ebuild)` while the resolver prints `dev-libs/p569virt-1: its dependency =dev-libs/p569prov-5.42* is not satisfied by dev-libs/p569prov-5.44`: the fast plan says "no visible ebuild" because the consumer has no slot in its @world walk (the ebuild is visible), a charter property 5 defect filed as #768 and pinned meanwhile. The other differences found, each pinned exactly: D-698 (the fast plan refuses `p698reinst`, the resolver reinstalls it, #769), A4 (under `--usepkg` the resolver does not read `DEPEND`, #769), A1 and A3 (the fast plan names a consumer with no ebuild or an unreducible recorded text, the resolver is silent, #768) and a pubgrub-only gap (no rebuild of a walked stale consumer, #770). `world-crosscheck.py` gains `[judge] stale-binding-fast-only` / `-resolver-only`, which are empty on the pinned real tree (smoke only).


**2026-11-16 - #764: the fast plan's build-time closure is one level deep, and what that costs is now pinned and measured.** `mrg --plan-world --sort depend` protects only the direct targets of a package's build dependencies from the runtime-edge cut, so a runtime dependency two levels below a build tool can merge after the package built with it. The owner keeps that (charter 2a is literal) and asked for a documented limitation, not a fix; the literal checker cannot see it, the strict PMS 8.1 model (kept as `LLM/evidence/02.764/strict_health_checker.py`) can. Live: `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_plan_world.py -k 764 -q` prints `3 passed`, and `cargo test --release -p portage-world w764` prints `3 passed`. On a root with world `dev-libs/w764ab` and an empty VDB (`R=$(mktemp -d); mkdir -p $R/var/lib/portage $R/var/db/pkg; echo dev-libs/w764ab > $R/var/lib/portage/world; F=$PWD/../pmtest/fixtures; ROOT=$R PORTAGE_RUNNING_ROOT=$R PORTAGE_CONFIGROOT=$F DISTDIR=$F/distfiles target/release/portuale mrg --plan-world --sort depend | grep w764`) the rows come out `w764am, w764at, w764ab, w764ax, w764au`; with `--json` instead, `python3 -I LLM/evidence/02.764/classify.py --vdb $R/var/db/pkg --filter w764 plan.json` reports `literal: 0` and one `depth2+` row, `dev-libs/w764ab-1 ... late dev-libs/w764au-1`. Two siblings are pinned: `w764c*` (the late package is genuinely needed, so the one-level cut is right and propagating the status would create a literal `build-order` failure) and `w764d*`, an observed defect (a cycle uncuttable only because of the build-used rule is ordered by the walk, the literal checker fails `w764du`, no report line; residue #771). Measured the same day with the same script: the host fast plan (349 rows) has 0 such rows (the strict model's 49 rows are all the openssl `:0/3=` binding move) and so does the bed's `FAST_world.json` (172 rows, 0 strict rows), verdict D0 in `LLM/evidence/02.764/before/verdict.txt`. The pins fail under cheap mutations (`after/red.txt`). Oracle: PMS 8.1 and charter 2/2a; no Portage comparison.

**#768 and #769: the fast plan judges a stale slot-operator consumer by the tree, and the resolver names one that has no ebuild left (2026-11-22, verified live with the final binary).** Build the scratch roots from a frozen copy of the fixtures (`cp -a ../pmtest/fixtures /var/tmp/768fx; bash LLM/evidence/02.768/mkroots.sh /var/tmp/768fx /var/tmp/768roots`) and probe with the environment of `LLM/evidence/02.768/probe.sh`: `F=/var/tmp/768fx; export PORTAGE_CONFIGROOT=$F PORTAGE_REPOSITORIES="$(cat $(find $F/etc/portage/repos.conf -type f | sort) | awk 1)"; R=/var/tmp/768roots/<root>; ENV="ROOT=$R PORTAGE_RUNNING_ROOT=$R DISTDIR=$F/distfiles"`, binaries `mrg` and `emerge` from `target/release` (copied to `/var/tmp/768bin`), resolver runs with `--pretend --update --deep --newuse --getbinpkg=n @world`. (1) Root `prov` (shared VDB `p569virt-1` recorded on `:0/5.42=`, outside the @world walk): `env $ENV mrg --plan-world --sort depend` prints `[ebuild  N     ] dev-libs/p569core-1.0:0`, `[ebuild     U  ] dev-libs/p569prov-5.44:0 [5.42]` and `[ebuild   R    ] dev-libs/p569virt-1:0` (the binding is repaired; before this slice it printed `dev-libs/p569virt (dev-libs/p569prov:0/5.42=, no visible ebuild)`, a wrong cause), while `env $ENV emerge --pretend --update --deep --newuse --getbinpkg=n @world` rebuilds nothing and prints `dev-libs/p569virt-1: its dependency =dev-libs/p569prov-5.42* is not satisfied by dev-libs/p569prov-5.44`. That difference is deliberate and open, not a corrected one: the fast plan reduces the recorded `||` best-visible first, the resolver installed-first (backlog #793, owner decision 2026-11-22). (2) Root `outpin` (`p698reinst-1` recorded on `=dev-libs/p569prov-5.42*`, outside the walk): `mrg --plan-world` ends its stderr with `plan-world: 1 stale slot-operator binding(s) not rebuilt: dev-libs/p698reinst (=dev-libs/p569prov-5.42* not satisfied by dev-libs/p569prov-5.44)`, the recorded atom and the moved provider, where it used to print the first `:=` token and no provider; the resolver NOTE lists `dev-libs/p698reinst-1: its dependency =dev-libs/p569prov-5.42* is not satisfied by dev-libs/p569prov-5.44` too. (3) Root `gone` (`p766gone-1` installed, no ebuild left): `emerge --pretend --update --deep --newuse --getbinpkg=n @world` now prints `dev-libs/p766gone-1: its dependency dev-libs/p569prov:0/5.42= was built against a sub-slot dev-libs/p569prov-5.44 does not have, and no ebuild of it is left to rebuild it from`, a line the resolver used to leave out (a corrected divergence: it was silent there; the fast plan names it as `dev-libs/p766gone (dev-libs/p569prov:0/5.42=, no visible ebuild)`). Pins: `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_plan_world.py -k "766 or 768" -q`. Oracle: the PMS slot-dependency rules and charter properties 1 and 5; no Portage comparison.

**#770: `--solver=pubgrub` rebuilds a walked stale slot-operator consumer, as the default solver does (2026-11-22, verified live with the final binary).** Build the scratch roots from a frozen copy of the fixtures (`cp -a ../pmtest/fixtures /var/tmp/770/fx; bash LLM/evidence/02.766/mkroots.sh /var/tmp/770/fx /var/tmp/770/roots`) and probe with `F=/var/tmp/770/fx; export PORTAGE_CONFIGROOT=$F PORTAGE_REPOSITORIES="$(cat $(find $F/etc/portage/repos.conf -type f | sort) | awk 1)"; R=/var/tmp/770/roots/pull`, then `env ROOT=$R PORTAGE_RUNNING_ROOT=$R DISTDIR=$F/distfiles /var/tmp/770/bin-after/emerge [--solver=pubgrub] --pretend --verbose --update --deep --newuse --getbinpkg=n @world` (the binary is a frozen copy of `target/release/portuale`, `emerge` a symlink to it). Root `pull` has world `dev-libs/p569pull` and an installed `p569virt-1` recorded on `dev-libs/p569prov:0/5.42=`. With `--solver=pubgrub` the plan now prints `[ebuild     U  ] dev-libs/p569prov-5.44:0/5.44::testrepo [5.42:0/5.42::testrepo]`, `[ebuild  rR    ] dev-libs/p569virt-1::testrepo` and, under the NOTE, the pair `(dev-libs/p569prov-5.44:0/5.44 ...) causes rebuilds for: (dev-libs/p569virt-1:0/0 ...)`, exit code 0; before this change the bridge ran the slot-operator scan with an empty walked set and printed no row for `p569virt-1`. The default solver prints the same rows, except that its provider row reads `[ebuild  r  U  ] dev-libs/p569prov-5.44...`: the `r` tag on the provider is still missing under pubgrub (backlog #780). A corrected divergence worth naming: on `emerge --solver=pubgrub --pretend --verbose --update --deep dev-libs/p569pull` (root `ctl`) pubgrub used to print a held-back plan (`[ebuild  N     ] dev-libs/p569pull-1`) with the false NOTE "No visible version of dev-libs/p569virt accepts dev-libs/p569prov-5.44"; it now prints the default solver's plan (provider `U`, core `N`, virt `rR`, pull-2 `N`), because the rebuild is filed before the hold-back check runs. The false NOTE remains on `-u @world` without `--deep` (#781) and the walked set ignores a bounded `--deep=N` (#783). Pins: `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_plan_world.py -k "770 or 766" -q`; Rust: `cargo test --release -p portage-repo pg770`. No L0 bed probe exercises this shape (`LLM/evidence/02.770/after/l0-probe-diff.txt`: 0 probes changed). Oracle: the PMS slot-dependency rules and charter properties 1 and 5; no Portage comparison.

**#773: `--solver=pubgrub` no longer rebuilds a consumer whose own tree ebuild pins the old provider; it names the consumer instead (2026-11-22, verified live with the final binary, sha256 `449f1e0d…`).** Build the scratch roots from a frozen copy of the fixtures (`cp -a ../pmtest/fixtures /var/tmp/773/fx; bash LLM/evidence/02.773/mkroots.sh /var/tmp/773/fx /var/tmp/773/roots`) and probe with `F=/var/tmp/773/fx; export PORTAGE_CONFIGROOT=$F PORTAGE_REPOSITORIES="$(cat $(find $F/etc/portage/repos.conf -type f | sort) | awk 1)"; R=/var/tmp/773/roots/a10`, then `env ROOT=$R PORTAGE_RUNNING_ROOT=$R DISTDIR=$F/distfiles emerge [--solver=pubgrub] --pretend --verbose --update --deep --newuse --getbinpkg=n @world` (`emerge` is a symlink to a frozen copy of `target/release/portuale`). Root `a10` has world `dev-libs/p569prov` and an installed `p573virt-1` recorded on `dev-libs/p569prov:0/5.42=`, whose tree ebuild needs `=dev-libs/p569prov-5.42*`. With `--solver=pubgrub` the plan now prints `[ebuild     U  ] dev-libs/p569prov-5.44:0/5.44::testrepo [5.42:0/5.42::testrepo]` and no row for `p573virt-1`, and the NOTE reads `dev-libs/p573virt-1: its dependency =dev-libs/p569prov-5.42* is not satisfied by dev-libs/p569prov-5.44` next to the same line for `dev-libs/p569virt-1`, exit code 0; before this change the same plan also printed `[ebuild  rR    ] dev-libs/p573virt-1`, a rebuild that could not bind to the provider the plan installs (a corrected divergence: pubgrub used to schedule it). The default solver is unchanged: `[ebuild  rR    ] dev-libs/p573virt-1` and the WARNING `=dev-libs/p569prov-5.42* required by (dev-libs/p573virt-1 …)` for the skipped provider upgrade, so the three planners still do not agree on this root (backlog #790 asks whether the default solver's rebuild is needed at all, #791 whether pubgrub should hold the provider back). Known limit: the check counts the consumer's tree atoms only through the `||` arm `selected_parent_atoms` picks (backlog #781). Pins: `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_plan_world.py -k 773 -q`; Rust: `cargo test --release -p portage-repo pg773`. L0 beds in both modes: 588/588 probe hashes unchanged, 0 unexplained (`LLM/evidence/02.773/after/`). Oracle: the PMS slot-dependency rules (`dependencies.tex`, `sec:slot-dep`) and charter properties 1 and 5; no Portage comparison.

**#772 — `plan-world` names a build cycle only when the produced order really breaks a build dependency (2026-11-22, branch `backlog/771-772-build-cycle-cut`; backlog #771 stays open).** Before, `mrg --plan-world --sort depend` printed one `build cycle with no serial order … (no order satisfies it …)` line per build-time strongly connected component, listing the members in discovery order as if they were a path: 11 members on the host plan, 26 on the bed plan, 187 on the emptytree plan, while the literal checker found no `build-order` failure on any of them. Now the plan checks its own final rows (charter 2a, literal; property 5): a line appears only for a build atom whose target is merged later and that no installed version, no earlier row and no other `||` arm meets, and the path in it follows real build edges. Run against a frozen copy of `target/release/portuale` (sha256 `b0b33538…53f5`, built at `132d4bc0`), with `F=$PWD/fixtures` and scratch roots in which `PORTAGE_CONFIGROOT=$F`, `ROOT` and `PORTAGE_RUNNING_ROOT` are the scratch root and `DISTDIR=$F/distfiles`. Root `db` has an empty `var/db/pkg` and the world file `dev-libs/w764db` (shape V3: `w764db` builds with `w764dt`, `w764dt` runs with `w764du`, `w764du` builds with `w764db`; `dt` is build-used so its runtime edge is not cuttable): `portuale mrg --plan-world --sort depend` prints `plan-world: this order builds dev-libs/w764du:0 before its build dependency "dev-libs/w764db", merged later; no build cycle joins them, so the order itself is wrong` and the rows `w764du-1`, `w764dt-1`, `w764db-1` in that order, exit code 0. Before this change the same plan printed no line at all for this shape, although the literal checker fails `w764du` on it; the order is unchanged, since the fix that would give `w764dt, w764db, w764du` was measured and moved 78 bed rows, so it did not ship (#771 is open; the order is still the walk's and the line now says so). Root `a` has world `dev-libs/w772aone` and `dev-libs/w772atwo`, both installed (`var/db/pkg/dev-libs/w772a{one,two}-1`, `SLOT 0`, `EAPI 8`, `repository testrepo`) and each building with the other (a build cycle the installed versions meet): the same command prints the rows `w772atwo-2` then `w772aone-2` (`[ebuild     U  ]`) and no cycle line, exit code 0; before this change it printed `plan-world: build cycle with no serial order: dev-libs/w772aone:0 -> dev-libs/w772atwo:0 -> dev-libs/w772aone:0 (no order satisfies it; …)` (a corrected divergence: a plan that breaks nothing is no longer called impossible; the same text is in `LLM/evidence/02.771-772/after/red-772.txt`). On the real plans the 11-, 26-, 187-member and two small emptytree lines are gone and the plan hashes are unchanged (`aac2bcf01cf5755c`, `55c313ca08697959`, `96bc81c1e57d5e49`, `LLM/evidence/02.771-772/after/plan-hashes.txt`). Pins: `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_plan_world.py -k "772 or 764" -q`; Rust: `cargo test --release -p portage-world -p portuale`. Residues: backlog #787 (`||` arm choice) and #788 (a late need another order avoids).

**2026-11-23 - #794: `emerge --depclean` keeps what `@profile` names and refuses when a kept package's dependencies cannot be read.** Charter property 1 (a depclean must not remove what the system still names). On the `seed-desk` desktop container (2231 packages, 237 world atoms, a user profile with 145 unstarred `packages` lines) portuale removed 286 packages that Portage kept: Portage's own `--depclean -pv` log shows every one of the 2231 `pulled in by` a root, 146 of them by `@profile`, while portuale seeded only the world file, the world sets and `@system`. Live check, the failing and the fixed shape: `cargo test --release -p portage-repo depclean` (`depclean_cleanlist_keeps_what_only_the_profile_set_reaches` asserts the three profile-only packages are listed without `profile_atoms` and only the orphan with it) and `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k test_794 -q` (a user profile `packages` naming `dev-libs/dcorphan` keeps it and its private dependency, and the statistics print `Packages in profile:  1`; with an empty `packages` file the same test fails with `[' dev-libs/dcorphan', ' dev-libs/dcorphandep']`). A package whose stored dependency string does not parse no longer counts as "no dependencies": `emerge --pretend --depclean` exits 1 naming `cat/pf (RDEPEND)` and lists nothing (`test_794_depclean_refuses_when_a_kept_packages_dependencies_cannot_be_read`). No threshold on the size of a removal, by the owner's decision of 2026-11-23. Residues #795, #796.

**#800 and #801: a full run from the same base ends identical to Portage (2026-11-26).** The `fs-test.sh` run `2026-11-26T12:25:22`, started from the snapshot `2026-11-24T22:10:08`, gives rc 0 for Portage and portuale, the same 40 packages added and 43 removed, a plan score of 100/100 and a depclean that removes the same four packages on both sides (`kmime`, `dependency-groups`, `wine-proton`, `wine-mono`) with 2228 required and no `!!!` line. Two earlier defects show in the older runs of the same base: `2026-11-25T08:36:59` (the scheduler built neither `quazip` nor `qmapshack`, depclean kept `wine-proton`/`wine-mono`) and `2026-11-25T21:13:04` (depclean kept both wine packages). Re-run: `./fs-test-remote.sh start --base 2026-11-24T22:10:08-00:00` from `loop-upgrade`; `fs-check.py` prints `tutto ok` when nothing differs.

**#804: more than one backtrack branch cannot shorten the wait on this `@world` (2026-11-27).** `PORTUALE_BACKTRACK_EXPLORE=4 portuale emerge -puDN @world` prints the measurement on stderr and leaves stdout byte-identical (`cmp` against the run without the variable) and the time unchanged (34.4-34.9 s both ways). Each of the two parallel walks reports `passes 15 settles 0 ... passes_sum 26.2s chain_max 26.2s loop_overhead 3.7s tail 5.1s`: the 14 restarts form one chain, so there is nothing to run in parallel; the time is in repeated passes. `PORTUALE_BT_TRACE=1` shows why: tries 3-14 mask `sci-libs/gdal-3.13.3[binary:11]` down to `[binary:1]`, one build per restart, each with the trigger `libjxl:0/0.13=` (residue #805), and the tail runs the best run's pass twice (residue #806). Over the 982 contract cases, 690 settle once and none has a better second settle.

**#805: the builds of a version that fail the same way are masked in one restart (2026-11-27).** `emerge -puDN @world` on this host took 34.5 s and 15 passes, 12 of them masking one more `sci-libs/gdal-3.13.3[binary:N]` each (`PORTUALE_BT_TRACE=1`); it now takes 20.5 s and 6 passes (`PORTUALE_BACKTRACK_EXPLORE=4` prints `passes 6 ... chain_max 11.6s`). The plan is byte-identical to the old run (`diff` of the two stdout files differs only in the footer, `(backtrack: 14/20)` against `(backtrack: 5/20)`). Builds bound another way are kept: in `cd ../pmtest && python3 -m pytest pytests-contract-suite -k test_805 -q`, builds 6, 5 and 4 of `app-misc/u257par-1` record the stale `u257prov:0/1=` and build 3 records `u257prov:2/2=`; the plan is `[ebuild N] u257prov-2:2` then `[binary N] u257par-1-3` with `backtrack: 1/20` (the same test against the code before the change reads `3/20`).

**#806: the tail of a search that does not settle no longer walks the best run twice (2026-11-27).** `PORTUALE_BACKTRACK_EXPLORE=2 portuale emerge -puDN @world` on stderr shows `explore tail pass_clone: 0.014s` where the old binary showed `naked_pass: 1.85s`; stdout of the old and new binary is byte-identical (`diff` empty over 1288 lines) and the run takes about 1.9 s less (19.6 s to 17.8 s).

**A target typed without its category is recorded in `world` (2026-11-27, from the outside pull request `twiligion/portuale#1`).** `emerge packagepkg` (no `dev-libs/`) used to merge `dev-libs/packagepkg-1.0` and print no `>>> Recording` line, so the package never reached `world` and a later `--depclean` would offer it for removal; the world record read the raw word and failed to parse it as an atom, while the resolver had already expanded it. `world_file_additions` now qualifies the word against the packages of the merge list, the same expansion the resolver uses. Run `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_portuale.py -k bare_name_target_is_recorded -q`: it merges into a scratch root and checks the `Recording dev-libs/packagepkg` line and the `world` file (the same test against the code before the change fails on the missing line). The Rust unit tests are `world_file_additions_qualifies_a_bare_name_target` and `record_world_atoms_qualifies_a_bare_name_per_entry`. A bare name that two packages of one merge list share across categories is still skipped, not guessed.

**#803: the resolution time is printed on a terminal (2026-11-26).** `emerge -p` used to print `Dependency resolution took  s (backtrack: 2/20).` on a terminal: the seconds were cut for the contract suite and the unit was left behind. Now a terminal gets the real value and a pipe keeps the byte-stable cut form. Run `script -qec "target/release/portuale emerge -pv sys-apps/less" /dev/null` and the line reads `Dependency resolution took 2.34 s (backtrack: 0/20).`; the same command piped (`... | grep took`) prints `Dependency resolution took (backtrack: 0/20).`. Unit test `cargo test --release -p portuale timing_line_prints_seconds_when_given`; the contract suite is unchanged (5054 passed), because its runs are not terminals.

**#774: a masked version of a holder is not a route (2026-11-27).** When an upgrade of a provider would break an installed holder's recorded pin, the resolver looks for a version of the holder that accepts the new provider. It used to take any ebuild, masked ones included, so a holder whose only accepting version was keyword-masked made the whole `-puDN @world` fail with `the requested targets depends on dev-libs/p774mask:0 2`. `holder_has_route` now skips candidates the user cannot install (`is_visible`), so the provider is withheld and the holder is named, in both solvers (charter properties 1 and 5). Run `cargo test --release -p portage-repo p774_a_masked_only_version_is_not_a_route` and, in `../pmtest`, `python3 -m pytest pytests-contract-suite/test_plan_world.py -k test_774 -q`; the fixtures are `dev-libs/p774mask-1` (pins 5.42) and `-2` (accepts 5.44, `~amd64`). The same change makes the #703 note true: it says "No visible version" and now means it.

**#775, #776: no change (2026-11-27).** #775's predicted refusal (the fast plan tests the newest visible version of a holder and refuses where the resolver routes via an older one) does not happen: on `p775pick` (installed 1 accepts the new provider, visible 2 pins the old one) both plans take the holder to 2 and neither refuses; pinned by `test_775_the_two_plans_agree_when_the_newest_holder_pins_the_old_provider`. #776 (three dependency keys against five under an explicit `--with-bdeps=n`) is a named divergence the owner accepted; fixing it would move `mrg`'s default away from the default resolver.

**#781: `--solver=pubgrub --update @world` no longer holds a provider back behind a holder that can follow it (2026-11-27, verified live with the final binary).** Build the scratch roots from a frozen copy of the fixtures (`cp -a ../pmtest/fixtures /var/tmp/781/fx; bash LLM/evidence/02.781/mkroots.sh /var/tmp/781/fx /var/tmp/781/roots`) and probe with `bash LLM/evidence/02.781/probe.sh /var/tmp/781/bin /var/tmp/781/raw/after` (`emerge` is a symlink to a frozen copy of `target/release/portuale`). Root `pull`, `emerge --solver=pubgrub --pretend --verbose --update --getbinpkg=n @world` (no `--deep`) used to print `[ebuild  N     ] dev-libs/p569pull-1` and the NOTE "No visible version of dev-libs/p569virt accepts dev-libs/p569prov-5.44": the provider was withheld, and the world package `p569pull` silently stayed at `-1` although `-2` is visible. It now prints `U p569prov-5.44`, `N p569core-1.0`, `R p569virt-1`, `N p569pull-2` and the NOTE for `p573virt-1` only, exit code 0, the default solver's rows (the `r` tag and the cause pair are still missing, backlog #780). Three causes were fixed: `||` arms on another package no longer veto a holder's route (`tree_route_atoms`), a provider move that a merged package requires is not withheld, and the holder scan is seeded by the plan's own dependencies as well as the world. Of the 33 probes of `LLM/evidence/02.770/after/probes.txt`, only `pull-u/pg` changed. Pins: `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_plan_world.py -k 781 -q`; Rust: `cargo test --release -p portage-repo co_upgrade`. The limit that stays is #808. Oracle: PMS `sec:slot-dep`, charter properties 1 and 5; the default solver's plan as a comparison only.

**#791 and #808: `--solver=pubgrub` holds a provider a pinned consumer cannot follow, and asks for the `||` arm that lets a consumer follow (2026-11-27, verified live with the final binary).** Build scratch roots from a frozen copy of the fixtures (`cp -a ../pmtest/fixtures /var/tmp/791/fx; bash LLM/evidence/02.791/mkroots.sh /var/tmp/791/fx /var/tmp/791/roots`) and run `ROOT=/var/tmp/791/roots/a10 PORTAGE_RUNNING_ROOT=$ROOT DISTDIR=/var/tmp/791/fx/distfiles target/release/emerge --solver=pubgrub --pretend --verbose --update --deep --getbinpkg=n @world` (with `PORTAGE_CONFIGROOT`/`PORTAGE_REPOSITORIES` from the fixture `repos.conf`, as `LLM/evidence/02.781/probe.sh` does). Root `a10` used to print `U p569prov-5.44` and a stale-binding NOTE for `p573virt-1`, whose tree pins `=p569prov-5.42*`; it now prints no provider row and the NOTE "not merged: 5.44 (dev-libs/p573virt-1 needs =dev-libs/p569prov-5.42*) / No visible version of dev-libs/p573virt accepts dev-libs/p569prov-5.44", exit code 0. Root `a808` (new fixtures `p808virt-1` with `|| ( =p569prov-5.42* p808other )`, `p808other-1`) used to refuse the rebuild; it now prints `U p569prov-5.44`, `N p808other-1`, `rR p808virt-1`, the default solver's rows. Gates: fmt, clippy 0 warnings, `cargo test --release` 3620 passed, pmtest suite 5066 passed. Pins: `cd ../pmtest && python3 -m pytest pytests-contract-suite/test_plan_world.py -k "791 or 808 or 773" -q`; Rust: `cargo test --release -p portage-repo pg791 pg808 follow_`. Oracle: PMS `sec:slot-dep`, charter properties 1, 3 and 5; the default solver as a comparison. Residue: #809.

**#809: an unmergeable `||` arm is a pin, not an abort (2026-11-27, verified live).** Roots from `bash LLM/evidence/02.791/mkroots.sh <frozen fixtures> <dest>` (root `a809`, fixture `p809virt-1` with `|| ( =p569prov-5.42* p809missing )`). `emerge --solver=pubgrub --pretend --verbose --update --deep --getbinpkg=n @world` on `a809` used to stop with "the requested targets depends on dev-libs/p809missing"; it now keeps `p569prov` at 5.42 and prints "not merged: 5.44 (dev-libs/p809virt-1 needs =dev-libs/p569prov-5.42*)", exit code 0, like the default solver's skip WARNING. Gates: clippy 0 warnings, `cargo test --release` 3621 passed, pmtest suite 5068 passed. Pins: `python3 -m pytest pytests-contract-suite/test_plan_world.py -k 809 -q`; Rust `pg809_bridge_treats_an_unmergeable_arm_as_a_pin`. Oracle: charter property 5; the default solver as a comparison.

**#780: a holder rebuild is tagged and named under pubgrub without `--deep` (2026-11-28, verified live).** Roots from `bash LLM/evidence/02.791/mkroots.sh <frozen fixtures> <dest>` (root `pull`). `emerge --solver=pubgrub --pretend --verbose --update --getbinpkg=n @world` used to print `[ebuild   R    ] dev-libs/p569virt-1` and a NOTE with no "causes rebuilds for" block; it now prints `[ebuild  rR    ] dev-libs/p569virt-1` and lists `p569virt-1:0/0` under `p569prov-5.44`, the default solver's lines. Gates: fmt, clippy 0 warnings, `cargo test --release` and the pmtest suite green (see evidence). Pins: `python3 -m pytest pytests-contract-suite/test_plan_world.py -k 780 -q`; Rust `cargo test --release -p portage-repo pg780`. Oracle: charter property 5; the default solver as a comparison. Residue: #810 (the provider row's own `r`, which the default solver prints only when a slot conflict files it).

**#783: bounded `--deep=N` is not a pubgrub-only gap (2026-11-28, witnessed, no code).** A throwaway fixture with a stale consumer two levels below a merge-bound package (recipe in `LLM/evidence/02.783/NOTES.txt`) gives the same plan on both solvers at `--deep=0`, `1` and `2`: the default solver's rebuild scan is not bounded by its walk either, so the entry's premise does not hold (WONTFIX). The `--deep=1` run on root `pull` did show a real difference, filed as #811: pubgrub prints `rR p569virt-1` without `N p569core-1.0`, which the rebuilt package needs. Oracle: charter properties 1 and 5; the default solver as a comparison.

**#811: a scanned rebuild under a deep bound gets its dependencies (2026-11-28, verified live).** Roots from `bash LLM/evidence/02.791/mkroots.sh <frozen fixtures> <dest>` (root `pull`). `emerge --solver=pubgrub --pretend --verbose --update --deep=1 --getbinpkg=n @world` used to print `[ebuild   R    ] p569virt-1` with no `p569core-1.0`; it now prints `[ebuild  N     ] dev-libs/p569core-1.0` and `[ebuild  rR    ] dev-libs/p569virt-1` with the "causes rebuilds for" pair, the default solver's lines. Pins: `python3 -m pytest pytests-contract-suite/test_plan_world.py -k 811 -q`; Rust `cargo test --release -p portage-repo pg811`. Oracle: charter property 1; the default solver as a comparison. Observation, not filed as a defect: for a rebuild member the bridge reads dependencies from the vdb record (as for any expanded installed package), where Portage rebuilds from the tree ebuild; the fixture root's vdb text equals the tree's, so no probe separates them yet.

**#815: a running-root build entry keeps the dependencies the walk had already visited (2026-11-28, verified live).** With a running root apart from `ROOT` (the bed's `FX_HOST_RUNNING_ROOT=1` shape, where Portage resolves `BDEPEND` in `/`), `app-misc/mopodman` used to plan `dev-go/momd2man` first, before the `mogo` and `mounzip` its own `BDEPEND` (`>=dev-lang/mogo-1.24:=`, `app-misc/mounzip`) names: the running-root cut dropped every `BDEPEND` edge to an already-visited package, and both had been visited through `mopodman`'s own `BDEPEND`. Now only an edge that closes a cycle is cut. Reproduce on the host: `F=$PWD/pmtest/fixtures; R=$(mktemp -d); mkdir -p $R/var/db; cp -a $F/var/db/pkg $R/var/db/; PORTAGE_CONFIGROOT=$F ROOT=$F DISTDIR=$F/distfiles PORTAGE_RUNNING_ROOT=$R emerge --pretend app-misc/mopodman` (with `emerge` a symlink to `target/release/portuale`) prints `mounzip, mogoboot, mogo, momd2man, moconmon, mocommon, mopodman`, Portage's order (bed `l0-fx-20261128T021124Z`); `PORTUALE_DEBUG_MERGE_GRAPH=1` shows `momd2man` with its children. Pins: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k two_root_bootstrap_chain -q` (red on the 2026-11-28 morning binary, green now) and Rust `cargo test --release -p portage-repo running_root_reach`. Bed: `l0-fixture-oracle-all.sh` 10/13 lists green (9/13 before; the other red lists are #816-#818), L0 resolver 120 probes, 0 UNEXPLAINED. Oracle: charter property 2 (`health_checker.py` checks order on a plan); Portage 3.0.83 as a comparison.


#816 — a plan that holds an update back for a pin the first walk never met is not kept (2026-11-28, verified live). On the slot-operator matrix (`provpkg` 1.0 -> 2.0, five installed consumers each bound by one dependency key), `emerge -pvuDN --oneshot dev-libs/consdep` used to print `Total: 1 package` and a skipped-update block naming `consbdep`, whose only binding is `BDEPEND >=dev-libs/provpkg-1.0:0/1=`. Portage plans `provpkg-2.0` plus the four consumers. Now the re-walk run with the world fed in is dropped when every update it withholds beyond the first walk's is held through build-time keys only. Reproduce on the host with the `fx` fixture staged by `stage.sh` (`FX_SLOTOP_BDEP=1`): `PORTAGE_CONFIGROOT=$FX ROOT=$FX PORTAGE_RUNNING_ROOT=$FX emerge -pvuDN --oneshot dev-libs/consdep` prints `Total: 5 packages (1 upgrade, 4 reinstalls)`. Pin: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k build_only_consumer -q` (red on the 2026-11-28 morning binary, green now). Bed: `slotop` list UNEXPLAINED 57 -> 13, all the `r` flag (#819). Oracle: charter property 3; Portage 3.0.83 as a comparison.

#818 — the `--backtrack=0` cycle abort lists the dual-root remainder flat (2026-11-28, verified live). With a running root apart from `ROOT`, `app-misc/g216top` used to print two extra `[nomerge]` ancestors (`g216top`, `g216mid`) in a different order; now it prints Portage's four rows, `g216top`, `g216mid`, `g216comp` (`ROOT`), `g216comp` (running root), and the same self-cycle block (rc 1). Reproduce on the host with a copy of `pmtest/fixtures` as `ROOT`/`PORTAGE_CONFIGROOT` and an empty directory as `PORTAGE_RUNNING_ROOT`: `emerge --pretend --color=n --backtrack=0 app-misc/g216top`. Pin: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k dual_root_remainder -q` (red on the 2026-11-28 binary, green now). Oracle: charter property 5; Portage 3.0.83 as a comparison.

#819 and #810 — the red `r` marks a reinstall, never an upgrade (2026-11-28, verified live). An upgraded slot-operator provider now prints `[ebuild     U  ]` however the search reached the plan; before, the default solver printed `[ebuild  r  U  ]` when its slot-conflict backtrack filed the provider into the replace set, while the same upgrade without a conflict, and `--solver=pubgrub`, printed a plain `U`. Portage's `--debug` shows where its `r` comes from: a slot conflict on the provider (the world's new version against the installed consumers' `>=provpkg-1.0:0/1=` pin) makes `_slot_operator_update_backtrack` file the installed provider, and the display turns that into `r  U`. Reproduce on the host with the `fx` fixture staged by `stage.sh` (`FX_SLOTOP_BDEP=1`): `emerge -pvuDN @world` prints `[ebuild     U  ] dev-libs/provpkg-2.0:0/2` and `rR` on the five consumers. Pins: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k "built_parent_update or test_598 or test_601 or test_602 or test_608" -q` (the `mbabilib`, `p569`, `p589b`, `p589d` and `w602` rows moved from `r  U` to `U`), and the unit test `a_merge_bound_upgrade_provider_is_not_force_reinstalled`. Bed: `slotop` list 0 UNEXPLAINED (19 explained, `slotop-provider-r-on-upgrade`). Oracle: charter property 5 (a mark means the same thing in every plan); Portage 3.0.83 as a comparison; owner decision 2026-11-28.

#817 — a pin holder follows the update, and the bed says so (2026-11-28, decided). The fixture `whpin` cell (`FX_WORLD_EXTRA=dev-libs/whtarget`, atomlist `l0-fixture-oracle-whpin.txt`) has `whtarget-1.0` pinning `~dev-libs/whblocker-1.0` while `whblocker-2.0` and `whtarget-2.0` are visible. Portage keeps `whblocker` back and merges `whpuller-2.0` only; portuale's #698 co-upgrade plans `whblocker-2.0`, `whpuller-2.0` and `whtarget-2.0` together, because the holder has a route to the new provider. Charter property 3 favours the portuale plan and property 1 holds, so the difference is kept on purpose. Reproduce the plan with the fixture tree staged with `FX_WORLD_EXTRA=dev-libs/whtarget` (the `whpin` atomlist's env): `emerge -p --update --deep --newuse --oneshot dev-libs/whpuller` against that root; portuale lists three `U` rows, Portage lists one. Evidence: the captured bed run `l0-fx-20261128T021203Z` regraded against `known-divergences-fixture-oracle.yaml`, where the entry `whpin-pin-holder-follows-update-698` explains its four findings (0 UNEXPLAINED). Not re-run live here; the bed was not run for this slice. Oracle: charter properties 1 and 3; #698 and Portage 3.0.83 as a comparison.

#778 — a stale binding of a masked-only consumer is named on both plans (2026-11-28, verified live). The fast plan already refused `dev-libs/hardmaskedpkg-1.0` (recorded `dev-libs/p569prov:0/5.42=`, its only ebuild `package.mask`ed) while the resolver stayed silent; by charter property 5 the problem is real (nothing can rebuild the consumer, and the user can unmask or unmerge it), so the resolver now says it. The stale-pin scan refuses a consumer with no visible ebuild in its installed slot, not only one with no ebuild at all, and the NOTE reads "no visible ebuild of it is left to rebuild it from". Reproduce: `python3 -m pytest pytests-contract-suite/test_plan_world.py -k "a2" -q` in pmtest (root `a2` in both solvers; it failed with "consumers only the fast plan names: hardmaskedpkg" before), and `cargo test --release -p portage-repo a_stale_consumer_with_only_a_masked_ebuild`. Oracle: charter property 5; PMS `sec:slot-dep`; no Portage output used.

#787 - the fast plan keeps the installed slot of a tied `||` group and still upgrades it (2026-11-28, verified live). `mrg --plan-world` ranked `|| ( dev-lang/python:3.15 dev-lang/python:3.14 )` by "is the package installed", so with only python 3.14 installed both arms tied and the first one pulled a new `python:3.15` into the host plan (12 requesters on the update plan, 29 on emptytree, all through `||`). Charter property 3 is met either way, so the owner chose (C): the arm now counts as installed only when the slot it names is installed, provided the fast plan stays fast (median 0.95 s to 0.96 s, 1.76 s to 1.78 s). Second owner requirement, from charter property 3: the installed slot still gets its newest visible version. Run, from the portuale worktree with the pmtest checkout beside it: `cargo test --release -p portage-world a_tied_or_group` (two tests: slot 2 unrequested; installed `w787p-1` upgraded to the visible `w787p-1.1`), `python3 -m pytest ../pmtest/pytests-contract-suite/test_plan_world.py -k 787` (the same two shapes through `mrg --plan-world --json`: no `w787p` slot-2 row, one `1.1` `upgrade` row for slot 1), and on the host `mrg --plan-world --sort depend | grep python` (no `dev-lang/python:3.15` row; `dev-lang/python-3.14.10_p1:3.14` stays an upgrade row). Both tests failed before the change (slot 2 `new`). The resolver and Portage still plan `python-3.15.2_p1` (backlog #820); proposing a new slot on request is #830. Evidence: `LLM/evidence/02.787/`; full suite 5083 passed, one flaky loopback ssh test that passes alone.

#788 and #771 — the fast plan builds a build dependency first when that removes a late need (2026-11-28, verified live). Shape `w772d*` has `w772duser-2` with `DEPEND` `w772dprov:=` and `w772dprov-2` with `BDEPEND` `w772duser`, `w772duser-1` and `w772dprov-1` (`0/1`) installed. The name-ordered walk builds `duser` first, which leaves its `:=` binding stale (PMS `dependencies.tex:348-350`); the plan now moves `dprov` first, which is legal because `dprov`'s build dependency is met by the installed `duser-1`. Reproduce: make a scratch ROOT with `var/lib/portage/world` holding `dev-libs/w772duser` and `dev-libs/w772dprov`, and `var/db/pkg/dev-libs/w772duser-1` (`SLOT=0`) and `w772dprov-1` (`SLOT=0/1`) with `CATEGORY`, `EAPI=8`, `repository=testrepo`; then `PORTAGE_CONFIGROOT=<pmtest>/fixtures ROOT=<root> PORTAGE_RUNNING_ROOT=<root> DISTDIR=<pmtest>/fixtures/distfiles mrg --plan-world --json --sort depend` prints the rows `w772dprov, w772duser` and no `before its build dependency` line (before: `w772duser, w772dprov` and the line); `LLM/evidence/02.788/roots.py` runs this and the other shapes. `w764d*` (`db -B-> dt`, `dt -R-> du`, `du -B-> db`) gives `w764dt, w764db, w764du` (before `du, dt, db` and a `build-order` finding), which closes #771; the real cycle `w772b*` keeps its order and its single line. Host `--plan-world` and `--plan-world=emptytree` JSON hashes are unchanged (`aac2bcf01cf5755c`, `55c313ca08697959`).

#790 — the `rR` of a consumer whose provider is held stays, by owner decision (2026-11-28, WONTFIX, traced live). On root `a10` (an installed `dev-libs/p573virt-1` that records only `dev-libs/p569prov:0/5.42=`, while its tree ebuild also pins `=dev-libs/p569prov-5.42*`) the default solver keeps `p569prov` at 5.42 and still prints `[ebuild  rR    ] dev-libs/p573virt-1`. The rebuild repairs no binding, but it re-records the tree's dependencies, and it is also what holds the provider: a scratch rule that dropped it made the plan upgrade `p569prov` and leave `p573virt-1`'s binding stale and unreported (`LLM/02.790-adversarial-review.md`), so the owner chose to keep it. The trace shows what keeps it: the scan files the consumer, the `prune_rebuilds` restart runs once and the scan files it again, the slot-conflict path never fires, and `slot_operator_eliminate_rebuilds` passes rules 1-6 and keeps it at rule 8 because the recorded text `{dev-libs/p569prov:0/5.42=}` differs from the tree text `{=dev-libs/p569prov-5.42*, dev-libs/p569prov:0/5.42=}`. On `a10pin` (the same consumer recording the tree's own text) the texts are equal, nothing is rebuilt, and every planner upgrades `p569prov` and only names the consumer (residue #823). Reproduce from a worktree: `bash LLM/evidence/02.790/mkroots.sh <fixtures copy> <dest>` (it needs `fixtures/` copied to `/var/tmp/790/fx`; the paths in `probe.sh` follow), then `bash LLM/evidence/02.790/probe.sh <out> a10 a10pin`; the filtered rows are in `LLM/evidence/02.790/before/a10.txt`, the trace in `before/trace-a10.txt` (made with `before/trace.patch`, a throwaway build). Oracle: charter properties 1 and 5; PMS `sec:slot-dep`; the `a10` row of `LLM/evidence/02.773/after/` as comparison; owner decision 2026-11-28.

#823 — `--solver=pubgrub` keeps the provider for an out-of-walk consumer that recorded its tree's own pin (2026-11-28, live-verified). Root `a10pin` (`LLM/evidence/02.823/mkroots.sh`: the shared fixture VDB plus an installed `dev-libs/p573virt-1`, not in the world, recording `=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=`, the text its tree ebuild records when built; no visible version of `p573virt` accepts `p569prov-5.44`): `emerge --solver=pubgrub --pretend --update --deep --newuse --getbinpkg=n @world` printed `[ebuild     U  ] dev-libs/p569prov-5.44 [5.42]` and only named the consumer in the stale-binding NOTE, and `health_checker.py --vdb` found two new `runtime-deps` failures for it. It now prints no `p569prov` row and `NOTE: One or more updates were not merged because an installed package cannot follow them:` / `  not merged: 5.44 (dev-libs/p573virt-1 needs =dev-libs/p569prov-5.42*)` / `  No visible version of dev-libs/p573virt accepts dev-libs/p569prov-5.44.`, the rows of root `a10`, and the checker finds nothing new. The refusal of the recorded pin now counts in `tree_refusal_fix` only when the consumer has no route (`holder_has_route`) and the holder pass has not already named it: a consumer whose newer version accepts the new provider (`p698upg-1`) does not cost the upgrade. Every request made for the move of a provider that is then withheld (co-upgrade rebuilds and atoms, `||` arm asks, display pairs) is withdrawn in every round (`withdraw_held_requests`), so a root mixing reached holders with a route and such a consumer no longer merges 5.44 while printing "not merged: 5.44"; the four `tests_p698` pubgrub pins on the shared `p698_root` (which holds such a `p573virt-1`) were updated by owner decision. Of the 23 S0 roots only `a10pin`'s pubgrub runs moved (`LLM/evidence/02.823/after/probes.diff`). Reproduce from a worktree: copy pmtest's `fixtures` to `/var/tmp/823/fx`, `bash LLM/evidence/02.823/mkroots.sh /var/tmp/823/fx /var/tmp/823/roots`, put the binary in `/var/tmp/823/bin/{portuale,emerge,mrg}`, `bash LLM/evidence/02.823/probe.sh <out> a10pin` and read `<out>/a10pin.pg-txt.out`; or `cargo test --release -p portage-repo pg823` and, in pmtest, `python3 -m pytest pytests-contract-suite/test_plan_world.py -k 823 -q`. The default solver (strict xfail) is #826 and the fast plan #827. Oracle: charter properties 1, 3 and 5; PMS `sec:slot-dep`; owner Q1 (A) and option (a) of plan 02.823. Portage 3.0.83 upgrades here (upstream bug 731150), not copied.

**A recorded `||` with an arm off the provider no longer holds the provider back (#793, 2026-11-28, live-verified).** The shared fixture VDB's `p569virt-1` is out of the walk and recorded `|| ( =dev-libs/p569prov-5.42* =...5.40* =...5.38* ~dev-libs/p569core-1.0 ) dev-libs/p569prov:0/5.42=`. `emerge --pretend --update dev-libs/p569prov` on the fixtures used to print `U p569prov-5.44` and a NOTE `dev-libs/p569virt-1: its dependency =dev-libs/p569prov-5.42* is not satisfied by dev-libs/p569prov-5.44` while rebuilding nothing, on both solvers; `mrg --plan-world` rebuilt it. Now `emerge --pretend --update dev-libs/p569prov` and the same with `--solver=pubgrub` print `U p569prov-5.44 [5.42]`, `N p569core-1.0`, `rR p569virt-1`, a "causes rebuilds for" block and no NOTE, and `--json` gives the rebuilt `p569virt` entry `required_by: [p569prov]`. A recorded plain pin still refuses: on a scratch ROOT (`mkdir r; cp -a fixtures/var r/; ` plus an installed `dev-libs/p698reinst-1` recording `=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=`; this is what `test_761_*` and `test_765_*` build) both solvers print `dev-libs/p698reinst-1: its dependency =dev-libs/p569prov-5.42* is not satisfied by dev-libs/p569prov-5.44` in the stale-binding NOTE. The three planners (`mrg --plan-world`, default, pubgrub) now agree on every `test_766_*` root. Reproduce: build, then `ROOT=<copy of pmtest/fixtures> PORTAGE_CONFIGROOT=$ROOT PORTAGE_RUNNING_ROOT=$ROOT target/release/portuale emerge --pretend --update dev-libs/p569prov` (default and `--solver=pubgrub`), or in pmtest `python3 -m pytest pytests-contract-suite/test_plan_world.py pytests-contract-suite/test_emerge_pretend_contract.py -k "793 or 761 or 765 or 766 or 580" -q`, and in portuale `cargo test --release -p portage-repo stale_pin_recorded_`. A plain `emerge dev-libs/p589bpull` now also upgrades the provider and rebuilds `p589bvirt` where Portage skips it (#833). Oracle: charter properties 1, 3 and 5; PMS `sec:slot-dep`; owner Q1 (A) of 2026-11-28.

2026-11-29, the open-backlog sweep (#826, #844–#856): the end state of a plan is consistent on all three planners, and the L0 bed shows it. A blocker that would unmerge a package installed consumers still need now either refuses (the consumer survives `--depclean`) or unmerges the removable consumers in the same run (`removal_orphans.rs`, `blockers.rs`), on the default solver, `--solver=pubgrub` and `mrg --plan-world`; an `||` arm that unmerges nothing wins over one that does; refusals are one grouped message; blockers recorded by installed packages are read by every planner. Reproduce: in pmtest `python3 -m pytest pytests-contract-suite/test_plan_world.py -k "844 or 845 or 848 or 849 or 850 or 852 or 856" -q`, and in portuale `cargo test --release -p portage-repo p844 p851 p854 p855 p856`. Bed: `sh LLM/tools/scope/scoperun.sh l0 /var/tmp/l0.log differential-test-bed/run/l0-resolver.sh` from pmtest, plus `L0_PORTUALE_OPTS=--solver=pubgrub` — 120 probes, 0 portuale violations on both, 0 unexplained. The per-pin table of #844 is in `helpers/844-pins.md`. Oracle: charter properties 1, 2 and 5; owner rules of 2026-11-28/29.

2026-11-29, #857 S0 — `sestante`, the companion multicall binary, answers `qatom` and `qlist` from any of the three VDB backends (live-verified). `cargo build --release -p sestante`, then `target/release/sestante qlist -e sys-apps/sed` and `qlist -e sys-apps/sed` (portage-utils) print the same files, as do the `-d`, `-o`, `-s`, `--showdebug` and `sys-libs/glibc` variants, and `qatom` agrees on five atoms in the default format and with `-p`. The `-I` family differs only in order: sestante sorts by `(category, pf)` in bytes, the original follows directory order. The same query over `files`, `sqlite:PATH` and `redb:PATH` (`--vdb`) is identical (`crates/sestante/tests/applets.rs`, `every_backend_gives_the_same_answers`), `--json` gives one object per line, and a read never creates or changes a database. Not covered yet: `--host` and the other applets (sestante is tested in this repository, not in pmtest, by owner decision) (plan `LLM/09.857-sestante-multicall.opus.md`).

## sestante S1: qfile, qsize, quse -I, qwhich -I (2026-11-29)

`sestante qfile /bin/sed`, `sestante qsize app-text/libmwaw`, `sestante quse -Iev readline` and
`sestante qwhich -I sed` read the installed-package database (any backend) without
writing to it. Run against the host's own installed packages, the output of `qfile`,
`quse -I` and `qwhich -I` equals portage-utils' line for line; `qsize` over every
installed package equals it too, except where a hard link is shared between two packages:
the first package to see the inode owns it, and sestante visits packages in sorted order
while the original follows directory order (`plasma-login-manager` vs `lightdm`). That
difference is deliberate: sorted order makes the output repeatable. Comparison with
portage-utils is a hint only; the behaviour comes from the VDB format.

## sestante S2: qdepends, qgrep -J, qcheck (2026-11-29)

`sestante qdepends -Qrqq sed` lists the installed packages whose runtime
dependencies name `sed`; `sestante qcheck sys-apps/sed` re-reads the files the
package recorded and prints `* 29 out of 29 files are good`; `sestante qgrep -J -c die
sys-apps/sed` counts matching lines in the installed ebuild. All three read the
installed-package database (any backend) and never write to it. Run against the
host's own packages, `qdepends`, `qgrep` and `qcheck` agree with portage-utils
on every sample tried, and `qcheck` over all installed packages has the same
result. Deliberate differences: dependency atoms keep the order they were written in
(the original prints a set order and rewrites a stored `(-)` USE default to `(+)`),
`qgrep` exits 0 whenever it printed something, and `qcheck -u` is refused because
sestante does not modify the system. The behaviour comes from the VDB format;
the comparison is a hint only.

## sestante S3: equery on the installed-package database (2026-11-29)

`sestante equery -N list sed`, `equery belongs /bin/sed`, `equery -N files sys-apps/sed`,
`equery -N size sed`, `equery check sed`, `equery -N depends sed`, `equery -N hasuse nls`
and `equery -N has USE nls` answer from the installed-package database (any backend)
without writing to it. As in gentoolkit, output that is not a terminal is the bare
quiet form and `-N` forces the headed one. Against the host's gentoolkit on real
packages, `files`, `belongs`, `size` and `check` are byte-identical (except the
header's trailing space), and `list`, `hasuse` and `has` differ only in the location
and mask columns, which need the tree (`[I--] [  ]` here). Deliberate differences, listed in the code
notes: no-match exits 1 (the original sometimes 0 or 3), `depends` reads only the
installed copy's dependency strings (the original prefers the tree), `belongs -f` is
searched anywhere in the path, and the tree-only options and modules (`-p -o -m`,
`uses`, `which`, `meta`, `keywords`, `depgraph`) say "not implemented yet" with exit 2.
The behaviour comes from the VDB format; the comparison is a hint only.

## sestante S4: qlop and genlop on emerge.log (2026-11-29)

`sestante qlop -l`, `sestante qlop -tH gcc`, `sestante qlop -cv` and `sestante genlop -l`,
`genlop -t gcc` read `/var/log/emerge.log` (or `-f FILE`, or `<root>/var/log/emerge.log`
with `--root`) through one shared parser and never write. Run over the host's real
299 000-line log, `qlop` equals portage-utils 0.97.1 byte for byte on about 40 option
combinations (merge, unmerge, sync, `-a`, `-c`, `-p`, `-E`, `-d`, `-F`), and `genlop` equals
genlop 0.30.12 on about 25. Deliberate differences are in the code notes: a missing log
exits 2, `qlop -d` does not skip lines whose time goes backwards, `genlop` pairs each
merge with its own end and shows real days instead of days modulo 7. `qlop -r` and
`genlop -c -i -p -q` (running processes, the tree, the network) say "not implemented
yet". The behaviour comes from the emerge.log format; the comparison is a hint only.

## sestante S5: --host (2026-11-29)

`sestante qlist --host=BOX -I` runs `sestante qlist -I` on BOX over `ssh` and prints what comes
back, with the remote exit status (`tests/host.rs` runs it through a stub `ssh` that executes
the command locally: the remote answer and the status 1 of a no-match query arrive unchanged).
When the host cannot be reached the exit status is 255 with `cannot reach host BOX`, and
nothing is answered locally, because that would describe the wrong machine. The remote
`sestante` must be on its `PATH`.

## sestante #858: the repository tree and the eix database (2026-11-29)

The tools that read the repository tree (md5-cache metadata through `repos.conf`) now exist:
`sestante qsearch`, `qkeyword`, `eshowkw`, `imlate`, `epkginfo`, `euse -i/-I/-a`,
`equery which|meta|depgraph|uses|keywords` and the tree side of `equery list -p -o -m`.
`sestante eix-update -o /tmp/p.eix` writes an eix database (format 39, from the file
`doc/eix-db.txt.in` of eix 0.36.9) and `sestante eix -n -c PATTERN` reads it; the host's own
`eix --xml` over our database equals, line for line, the output over the database the real
`eix-update` writes for the same tree (`crates/sestante/tests/eix.rs`). Against the host's tools
on real packages, `eshowkw`, `epkginfo`, `qsearch`, `equery uses|which|meta|list -p` are byte
identical on about 80 option combinations; deliberate differences (sorted output, exit 1 on no
match, `id (type)` remote ids, user `package.*` files not read by `eix`) are in the code notes
under `LLM/code-notes/sestante/applets/`. Visibility is computed from the profile chain and
`package.accept_keywords/mask/unmask` without the portuale resolver; `epkginfo -S`, `eix -x -v -f -p`,
`euse -E/-D` and the tool writers (`ekeyword`, `ebump`) are not done. The behaviour comes from
the PMS and the md5-cache and eix database formats; the comparison is a hint only.

## sestante #858 follow-up: eix sources ebuilds, real profile chain, imlate, enalyze (2026-11-29)

`sestante eix-update` no longer skips ebuilds that have no md5-cache entry: it sources them
through `portuale emerge --regen` on a scratch copy (the repository's own cache is never
written) and, run with `--root /` on this host's tree (19510 packages), `eix --xml` over its
database equals the one over the real `eix-update` database except `dev-build/bazel-3.7.2-r1`,
whose eclass dies under EAPI 7 and is listed empty with a warning. `equery uses`, `euse`,
`eshowkw`, `qkeyword` and `equery which` now read the profile chain, `make.conf` and the user's
`package.*` files through the `portage-profile` crate (about 570 lines of hand-written parsers
removed), which adds `use.stable.*` masks and the user's `package.mask` (`sestante eshowkw
sys-devel/gcc` shows `[M]` because `/etc/portage/package.mask` masks `sys-devel/gcc:15`).
`sestante imlate -m amd64 -t x86 --mtime 30` follows the manpage (defaults, `--version`,
comma-separated `-C`, `-M`, `-f`). `sestante enalyze analyze keywords` and `rebuild keywords -p`
equal gentoolkit's `enalyze` byte for byte; `enalyze` is read only, `rebuild` without `-p` is
refused. Behaviour comes from the file formats and the owner's manpage; the comparison is a hint.

## sestante #859: binary packages and Manifests, read side (2026-11-29)

The binary-package code moved out of the `portuale` binary into the library crate
`crates/portage-binpkg`, so `sestante` reuses it instead of copying it (the whole workspace
tests and the pmtest suite stay green). On top of it: `sestante qxpak -l PKG.xpak` and
`qtbz2 -s PKG.tbz2` list and extract xpak/tbz2 files and, as an extension, a gpkg's metadata
(on a `.xpak` and `.tbz2` built with the host tools, `-l`, `-lv`, `-xv`, `-xO`, `-s`, `-t` equal
portage-utils 0.97.1 byte for byte); `qpkg -c -p` and `-E -p` list the binpkgs in `$PKGDIR`
that are not installed or have no ebuild (gpkg through the `Packages` index or a directory
scan); `qmanifest` checks size and every digest of the Manifest tree (`app-arch/7zip` with
`--distdir`: 8 files, 0 failures; the 61 thin Manifests of `app-shells`: 0 failures);
`qtegrity` compares IMA measurements with the known-good store. Nothing here writes: the
create and join forms, `qpkg` deletion, `qmanifest -s/-g` and `qtegrity -a` answer "not
implemented yet" (exit 2). Gaps: `Manifest.gz`, PGP signature checks, `gemato`. The
behaviour comes from the xpak/gpkg/Manifest2 formats; the comparison is a hint only.

2026-11-29, sestante `gemato` (read side of #859): `sestante gemato verify DIR` checks a
Manifest tree (nested Manifests verified before they are read, stray and missing files,
`IGNORE`, size and hash mismatches, a signed top Manifest through the system `gpg`);
`gemato hash FILE` prints the digests. Proof: `cargo test --release -p sestante --test gemato`
(10 tests over hand-made trees, one with a real `gpg` signature). `create`, `update` and
`gpg-wrap` answer "not implemented yet" (exit 2). Behaviour comes from GLEP 74 and
`docs/gemato.md`; the host gemato was not compared.

### sestante writers for Manifests, binary packages and the integrity list (2026-11-29)

`sestante gemato create DIR` plans a whole Manifest tree in memory, writes it only if the plan succeeded (temp file plus rename, children before the top Manifest), and `sestante gemato verify -k DIR` then accepts it. Try: `sestante gemato create -p ebuild /tmp/t && sestante gemato verify -k /tmp/t; echo $?` gives 0. `qmanifest -g`, `qxpak -c`, `qtbz2 -j`, `qpkg -c`/`-E` and `qtegrity -a` write only the files they name. `quickpkg`, `qmerge` and `gemato gpg-wrap` stay refused.

### sestante configuration, cleaning and mirror tools (2026-11-30)

`etc-update`, `dispatch-conf`, `env-update`, `eclean-dist`, `eclean-pkg` (the `eclean` dispatcher was removed in #866), `eread`, `elogv`, `revdep-rebuild` (report only), `mirrorselect` and `emirrordist` are applets. Each writing one lists by default and writes zero bytes, or needs an explicit flag, and refuses a path that leaves `--root` through a symlink. Try: `sestante --root=/tmp/r env-update --check; echo $?` prints `would write <path>` and exits 1 when `etc/profile.env` is stale, and a second run after `sestante --root=/tmp/r env-update -n` exits 0 with no output. `eselect` and `ebuild` are not sestante material (owner decision); `catalyst` and `crossdev` are not done.

### sestante dispatch-conf menu, catalyst and crossdev (2026-11-30)

`dispatch-conf` on a terminal shows a diff per pending update and asks use-new, zap, skip or quit; off a terminal it only lists. `catalyst -f SPEC` checks a stage spec and `catalyst --plan -f SPEC` prints the artefact paths without creating anything; `crossdev -t aarch64-unknown-linux-gnu --show-target-cfg` prints the derived ARCH, category and package atoms, and `--init-overlay` is the only way it writes. Both were written from memory of the originals, with no source to compare, so every guess is marked UNSURE in their code notes. Running a catalyst target or a crossdev build is not done.

### VDB package moves reach the `metadata` snapshot (2026-12-01)

After a package move such as `x11-terms/ghostty` to `gui-terms/ghostty`, the rewritten `RDEPEND` of an installed package is also what `emerge --depclean` reads. Before, the sealed `metadata` snapshot kept the old atom and `depclean` stopped with `~x11-terms/ghostty-terminfo-1.4.0 pulled in by gui-terms/ghostty-1.4.0-r2` (fs-test run `2026-11-30T18:00:06-00:00`: Portage removed 5 packages, portuale none). Run `cargo test --release -p portage-vdb replace_file`: `replace_file_keeps_the_valid_snapshot_current` seals an entry, rewrites its `RDEPEND` and reads the new atom, and the entry directory mtime does not change. By hand: take a VDB entry whose `metadata` has a valid `#dir_mtime`, run `emerge -pv --depclean` after a `move` of one of its dependencies, and the halt no longer appears.
## sestante dispatch-conf (865)

`dispatch-conf` now reads every `dispatch-conf.conf` key, merges and edits interactively, and keeps the `.dist` archive honest. A comment-only update is auto-merged, archived and logged: with `etc/app.conf` holding `a=1`, `etc/._cfg0000_app.conf` holding `a=1` plus `# tuned`, and `log-file=/var/log/dc.log` in the conf, `sestante dispatch-conf --root /tmp/dcproof --auto /etc` prints `merged: /etc/app.conf: ` and exits 0; the target gains the comment line, `var/log/dc.log` (created mode 0600) holds the `---`/`+++` diff, and `etc/config-archive/etc/app.conf.dist` holds the distributed update. A `use-rcs=yes` conf exits 2 without touching anything, a log path escaping `--root` (even through a symlinked final component) exits 2, and after an interactive `m`+`u` merge a later `--auto` with `replace-unmodified=yes` leaves the user merge pending instead of overwriting it.

## sestante eclean dispatcher removed (866)

`sestante eclean` is no longer an applet: only `eclean-dist` and `eclean-pkg` remain, sharing one engine. Try: `sestante eclean; echo $?` prints `sestante: unknown applet "eclean"` and exits 2, while `sestante eclean-dist -p --root /tmp/r; echo $?` still lists what it would delete and exits 0. Nothing else changed: distfiles candidates stay top-level regular files of `DISTDIR`, packages candidates stay the files the `PKGDIR` index names, and `-p` still writes nothing.

## sestante eix colour (867)

`sestante eix` colours its leading status mark when the output is a terminal, or always with `-F`/`--force-color`/`--color=always`, and never with `-n`/`--nocolor`/`--color=never`, with `NO_COLOR`, `--json`, `--format` or `--only-names`; a bad `--color` value exits 2 by sestante decision (host eix 0.36.9 accepts it). The last of `-F`/`-n` wins and `--color` overrides both, all probed on host eix 0.36.9. Try: `sestante eix -e foo -F --root /tmp/r | cat -v` shows `^[[1m` around the mark even piped, and the same with `-F -n` shows none. The missing-options plan is `LLM/09.867-sestante-eix.opus.md` (Status proposed, slices S1–S8 from host `eix --help` and `man eix`; the five `restrict-*`/`properties-*` options belong to S5).

## sestante elogv viewer (868)

On a terminal `sestante elogv` opens a viewer: search box on top (`/`), a table of `Category | Package | Type | Date` with per-column sort keys (`a p c t`, `r` reverses), the selected log below (Space pages), and a status line with the position, the shown/total counts and the number of elog files. Packages in `var/lib/portage/world` print bold, others normal; the list starts newest-first, nothing is ever written (a restart resets sort, search and selection), and new files appear on the 500 ms refresh keeping the selection. Piped, `--json` or `-f` output is the old listing line per file. Try: `sestante elogv --root /tmp/r | head -2` lists `cpv  date  INFO=n ...` lines and exits 0, while the same on a terminal opens the table. Type is the highest class present (`ERROR > WARN > LOG > QA > INFO`, per upstream elogv 0.8.4; `summary.log` excluded), checked deterministically through ratatui's `TestBackend`.

## sestante emaint sync (869)

`sestante emaint sync` syncs the repositories named in `<root>/etc/portage/repos.conf` with git, rsync or webrsync child processes and stamps `<root>/var/cache/sestante/last-sync`. It writes at once — there is no `--check` and no dry run, said so in `--help` — honouring `sync-git-verify-commit-signature` and `sync-openpgp-key-path`, and every repository path is confined below `--root` (`..` and symlink escapes exit 2 before any child runs; the system tempdir holds only the throwaway `GNUPGHOME`). Try: with a `repos.conf` pointing `sync-type = git` at a local bare repo, `sestante emaint sync --root /tmp/r` prints `sync: synced: gentoo: git <uri>` and exits 0, and a second run after an upstream commit fast-forwards it. Portuale's own `--sync` non-goal is unchanged.

## sestante emirrordist S2 (870, partial)

`-j` is now real parallelism: the Manifest check phase runs on N threads and the rows are sorted afterwards, so output never depends on the thread count. `--load-average` is a validated float that drops the check to one thread when `/proc/loadavg` is over it, `--tries` a validated integer honoured by the fetch flow, and `--distfiles-local` exempts its names with a writable-directory check. Try: `sestante emirrordist --root=/ --distfiles /var/cache/distfiles --dry-run -j4 --repo gentoo` prints `6429 ok, 62424 missing, 0 bad, 744 unused` and exits 1. Fetching, the deletion/recycle databases, the cpv-annotated logs and the content-hash layout stay owner-gated (residues #904–#908); the dry run never writes.

## sestante enalyze verification (871)

`enalyze` was checked against gentoolkit 0.8.2 on the live host (~2100 installed packages) and pinned by fixture tests: `analyze keywords` and `rebuild keywords -p` are byte-identical, counts, state markers, the IUSE `+`/`-` default semantics and `--json` agree, and the original's `rebuild use` crash (it sets `.slot` on an immutable atom) is implemented from the source logic instead. Try: `sestante enalyze --root=/ analyze keywords` prints the `Keyword  System  #pkgs` table with `amd64 ... default  1105`. The refusals (`pkguse`, `unmask`, `-p`, bare `rebuild`) are confirmed decisions, not gaps — no residue was filed.

## sestante equery low-risk slices (872, partial)

Six read-only slices landed: `belongs -h`/`--earlyout`, `depends -d`/`--direct` (silent no-op like the original), `files -e`/`--exact-name`, `has`/`hasuse -i`/`--installed` (compat no-op), `size -e` (warns and continues), `meta -S`/`--stablereq`. Try: `sestante equery --root=/ belongs -n /bin/sed` prints `sys-apps/sed`, and `sestante equery --root=/ meta -S sys-apps/sed` prints the stabilisation line. Everything tree-dependent (reverse-deps over all versions, tree search, binpkg-missing, eshowkw flags) is residues #909–#911, #913 (`files -f conf` and `equery -h <module>` have since landed: #912, #914).

## sestante etc-update real gaps (873)

Every option, conf key and menu item was compared with the host original; two real gaps were filled and the rest confirmed deliberately missing under the never-prompts contract. `-v` now dumps the effective settings (root, scan, protect-mask union, mode, pending count) to stderr, and hidden directories are pruned from the walk like the original's `-name '.*' -type d -prune`. Try: `sestante etc-update --root=/tmp/r -v` prints `etc-update: root=/tmp/r`, `scan=...`, `protect-mask=...`, `mode=list`, `pending=0`. No prompt, no write without an explicit automode: unchanged.

## sestante euse editing (874)

Owner 2026-11-30 lifted the "never writes" rule for `euse`, and the editing forms landed: `-E`/`-D`/`-R`/`-P` on `USE=` in `make.conf` (file or directory shape) and `-p` on `package.use` (file or directory shape), atomic tmp-file plus rename, `--root`-confined with symlink escapes refused, `--pretend` dry run and `--json` per-flag report. Try: `sestante euse --root=/ -E acl --pretend` prints `would write /etc/portage/make.conf: USE="acl"` and exits 0 while the file is untouched. The profile reader does not read the `make.conf/` directory shape yet (residue #903, warns on stderr).

## sestante genlop -c -i -p (876)

`genlop` now answers the three missing queries from the log plus VDB under `--root`: `-c` joins sandbox processes in `<root>/proc` to unfinished merge starts (elapsed time, ETA from the trimmed newest-ten mean), `-i` prints totals, the average and the installed ebuilds with USE/CFLAGS, `-p` predicts pending merges from piped `emerge -p` lines, and `-q` parses as a no-op. Try: `sestante genlop --root=/ -i sys-apps/sed` prints `Total builds: 16`, `Global build time: 17 minutes and 43 seconds`, `Average merge time: 1 minute and 6 seconds`. Deterministic except the real-time elapsed clock, which the tests pin by shape only.

## sestante mirrorselect -r (878)

`-r` ranks rsync mirrors by TCP-connect probe (64-way parallel, ms then URL for a stable order) and prints the fastest as `sync-uri = rsync://...`; `-o` writes that line into `<root>/etc/portage/repos.conf/gentoo.conf`, explicit flag only. No `SYNC=` in `make.conf` (deprecated: `-r -w` is exit 2). Try: with a local listener on 18999, `sestante mirrorselect -r -m /tmp/mirrors.txt` prints `mirrorselect: 1 of 2 mirrors chosen` and `sync-uri = rsync://127.0.0.1:18999/gentoo`. Review #878 extended the `resolve_inside` confinement check to the nearest existing ancestor, so a `repos.conf` linked out of the root exits 2 before anything is created (pinned end to end).

## sestante q* completion (879, partial)

Ten read-only slices closed the portage-utils 0.97.1 gaps: `qlist -U`/`-c`/`-m`/`-F`, `qatom -c`/`-s`/`-l`, `qdepends -R`, `qgrep` tree and eclasses, `quse` tree/`-a`/`-L`/`-D`/`-F`, `qwhich -t`/`-b`, `qcheck -P`/`-p`, `qfile -o`/`-x`, `qsize -F`, `qmanifest -p` — each differential-probed against the host original where one exists. Try: `sestante qlist --root=/ -IU sys-apps/sed` prints `sys-apps/sed acl nls xattr`; `sestante qatom -c '>=sys-apps/sed-4' sys-apps/sed-4.9` prints `>=sys-apps/sed-4 == sys-apps/sed-4.9`; `sestante qfile --root=/ -o /bin/sed /no/such/file` prints `/no/such/file` and exits 1. `qpkg`/`qmerge` are plan-only (`LLM/09.879-sestante-qstar.opus.md`); residues #915–#922 (`qmerge` owner-gated, `qlop -r`, `format.rs` edge, `qlist -k`/`-t`).

## `portuale ebuild` has no dry run any more (#863 S1-S4, partial, 2026-12-01)

Before, one command in a list that was not real turned the whole call into
`ebuild: dry run -- ...` with exit 0 and nothing run: `ebuild x.ebuild compile clean`
did nothing. Now the whole list is checked first and every command is run or refused by
name. Live check on the fixture repo (the plan 02.863 premise table, S0, is
`LLM/evidence/02.863/s0-stubs.txt`):

```
PORTAGE_TMPDIR=$(mktemp -d) portuale ebuild fixtures/repo/dev-libs/phasepkg/phasepkg-1.0.ebuild unpack clean   # rc 0, tmpdir empty after
portuale ebuild fixtures/repo/dev-libs/phasepkg/phasepkg-1.0.ebuild compile rpm   # rc 1, runs nothing:
# ebuild: rpm is not supported by portuale (no rpmbuild integration); use "package" for a binary package
DISTDIR=$(mktemp -d) GENTOO_MIRRORS=$PWD/fixtures/distfiles portuale ebuild fixtures/repo/dev-libs/p863fetch/p863fetch-1.0.ebuild fetchall   # both distfiles
```

`clean`, `help`, `nofetch`, standalone `instprep`, `fetch` and `fetchall` are real;
`rpm`, `depend`, `cleanrm` and `--version` are refused by name. `digest`/`manifest` and
`--skip-manifest` for `fetch` are not done yet (they answer "not implemented yet", rc 1,
never rc 0).

## `portuale ebuild digest` writes the Manifest Portage accepts (#863 S5-S6, 2026-12-01)

`digest` and `manifest` are one command. It fetches what has no usable `DIST` entry (no
digest check: the Manifest is made from what arrives), keeps complete existing entries
unless `--force` names this ebuild, and writes the Manifest in Portage's byte format
(hash names sorted, entries sorted by type then name, no write when nothing changed).
A thin repo (`thin-manifests = true`) gets `DIST` lines only; any other repo also gets
`EBUILD`, `MISC` and `AUX` lines. The pinned bytes are what host Portage 3.0.83 wrote for
the same package (`pmtest/fixtures/digest-expected/`), and host Portage `ebuild ... fetch`
reads both files without a digest complaint. Try, with a scratch copy of the fixture package
in a repo whose `metadata/layout.conf` says `thin-manifests = true`:

```
GENTOO_MIRRORS=$PWD/fixtures/distfiles DISTDIR=$(mktemp -d) portuale ebuild <copy>/dev-libs/p863digest/p863digest-1.0.ebuild digest
# >>> Creating Manifest for <copy>/dev-libs/p863digest   (Manifest: two DIST lines)
```

`ebuild --skip-manifest <file> fetch` fetches without verifying digests and says so on
stderr; combined with `digest`/`manifest` it is refused.

### `portuale portageq`: all 34 commands but the `jobs` writer (backlog #862, slices S0-S7)

`portuale portageq <command>` now answers every user-facing command of Portage's `bin/portageq`: the two old ones plus `mass_best_version`, `match`, `metadata`, `contents`, `owners`, `list_preserved_libs`, `expand_virtual`, `best_visible`, `mass_best_visible`, `all_best_visible`, `get_repos`, `get_repo_path`, `master_repositories`, `repositories_configuration`, the eclass and license lookups, `envvar`, `is_protected`, `filter_protected`, the single-value queries, `colormap`, the deprecated aliases and `jobs` (the reader; the writer came with the observability slices, see below). Each answers from the reader the rest of portuale uses, so a sqlite or redb root works where Portage's Python `portageq` cannot see it. Live, on the fixture root (`cd fixtures; export PORTAGE_CONFIGROOT=$PWD ROOT=$PWD`):

```
$ portuale portageq get_repo_path $PWD testrepo overlay     # one path per name
$ PKGDIR=/x portuale portageq envvar -v PKGDIR              # PKGDIR=/x  (the environment wins)
$ portuale portageq expand_virtual $PWD virtual/libc        # sys-libs/glibc  (the satisfied || branch)
$ portuale portageq best_visible $PWD installed dev-libs/omaskedinstalled   # empty line, rc 1 (package.mask)
$ portuale portageq jobs --json                             # [] (hint on stderr: FEATURES lacks observability)
```

The expected values come from the PMS (repository names, `eclass/` and `licenses/` layout) and from owner decisions; Portage's `bin/portageq` was the hint for argument shapes and exit codes. Tests: `crates/portuale/src/portageq/command_tests.rs`, built on scratch roots, not the shared fixtures.

**#951: `portageq jobs` shows what a merge is doing.** With `FEATURES="observability"` a running merge publishes its counters (`running`, `completed`, `total`, `failed`, `merge_wait`, the `--jobs` limit as `max`) and one row per package in flight, with the phase the build chain is in; the row becomes a `merge` row when the build ends, reads `merge-wait` while queued, and disappears when the package merges or fails. Live, in the L1 bed container (`L1_EXTRA_FEATURES=observability L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt`; the log `portuale.jobs.log` samples `portuale portageq jobs --json` every 0.2 s while glibc and bash merge):

```
"completed": 0 ... "cpv": "sys-libs/glibc-2.43-r4", "kind": "merge", "running": 1, "total": 2
"completed": 1 ... "cpv": "app-shells/bash-5.3_p20-r1", "kind": "merge"
"completed": 2, "running": 0, "tasks": []
```

The schema is Portage's schema 1 (`lib/_emerge/_observability.py`, `build_snapshot`), used as a hint; the reason is the charter's fifth property (the operator can see what is happening). The same merge with the feature off (`l1-20261202T120144Z`) and on (`l1-20261202T120415Z`) has no unexplained difference and introduces no health failure. Tests: `a_task_row_follows_build_then_merge_then_goes` and `source_merge_plan_publishes_a_socket_row_and_cleans_up` (a `-j2` run whose polled snapshots carry the package's build row with its phase). Not covered: `--buildpkgonly` and `--fetchonly` runs, and the phase of the merge half (#952).

### `portageq repositories_configuration` keeps portuale's own text (backlog #924, S1 cut)

Byte parity with Portage's `config_string()` is a documented cut: no caller needs Portage's exact text. S0 captured host Portage 3.0.83 against portuale on the 7-section fixture root (`LLM/evidence/02.924/`): every repo-identifying fact agrees (names, `repo_name` renames + aliases, locations, priorities including the `-1000` main-repo default, `masters` values including the main-repo fallback); the delta is Portage-internal `sync-*`/`volatile` defaults, alphabetical-vs-priority section ordering and empty `masters = ` lines, and `emerge --info` reads a separate renderer. So `render_repos_conf` (`crates/portuale/src/portageq/repos.rs`) is unchanged and the pin holds portuale's own text. Try, on the fixture root (`cd fixtures; export PORTAGE_CONFIGROOT=$PWD ROOT=$PWD` with `PORTAGE_REPOSITORIES` set to the `repos.conf` text so the host global adds nothing):

```
$ portuale portageq repositories_configuration $PWD    # [DEFAULT] + one section per repo, own keys
```

Expected: `[DEFAULT]` with `main-repo = testrepo`, then one `[name]` section per repo carrying `location`, `masters` (only when non-empty), `priority`, `aliases`/`sync-type`/`sync-uri` when set — and no `auto-sync`, `volatile` or empty `masters = ` lines. Test: `repositories_configuration_names_every_repo` (hermetic `PORTAGE_REPOSITORIES`, `repos_config` alias prints the same text).

### `portageq pquery` is Portage's package query (backlog #923, S2)

`portuale portageq pquery` now follows Portage 3.0.83's pquery branch: one `cat/pkg-ver` line per visible version, oldest first; `-n`/`--no-version` collapses them to one `cat/pkg` per package; a miss prints nothing and exits 0; an invalid atom prints `ERROR: Invalid atom: '<arg>'` on stderr and exits 2; and a bare first word that is an atom also runs the query. `--maintainer-email` reads the shared S1 `metadata.xml` maintainer reader, `--orphaned` matches an existing `metadata.xml` with no package maintainers (a missing file is not orphaned), and there is no herd search: a positional herd name is a package-name atom. Live, from the repo root with the fixture root (`fixtures`):

```
$ export PORTAGE_CONFIGROOT=$PWD/fixtures ROOT=$PWD/fixtures
$ export PORTAGE_REPOSITORIES="$(cat fixtures/etc/portage/repos.conf/repos.conf)"
$ ./target/release/portuale portageq pquery 'dev-libs/p863digest*'
dev-libs/p863digest-1.0
dev-libs/p863digest-2.0
$ ./target/release/portuale portageq pquery -n dev-libs/p863digest
dev-libs/p863digest
$ ./target/release/portuale portageq pquery --maintainer-email nobody@example.com | wc -c
0
$ ./target/release/portuale portageq pquery '!!!'; echo $?
ERROR: Invalid atom: '!!!'
2
```

The expected bytes are the S0 capture of host Portage 3.0.83 (`LLM/evidence/02.923/before.txt`, 9 legs; `decision.txt` for the miss-vs-invalid distinction). Tests: `crates/portuale/src/portageq/pquery.rs`, built on scratch roots, not the shared fixtures.

### `portageq jobs` renders cgroup resource counters (backlog #925, S2)

Every `portageq jobs` task line now carries the producer's optional `resources` object as Portage's `  [pairs]` suffix, in `_RESOURCE_FIELDS` order and with its labels: `CPU: 12.34s (2.10x)` (seconds plus the mean parallelism from the task's own `build_elapsed`, present only when that duration is known and positive), then `Mem`, `MaxMem`, `Swap`, `MaxSwap`, `ZSwap`, `I/O R`, `I/O W` through `bytes_to_human` (binary units, two decimals, space before the unit). A counter the kernel reported renders even at zero; an absent, empty, non-object or unreadable object adds nothing, and neither `jobs` nor `emerge --status` can fail or warn on it. The bytes are host Portage 3.0.83's own `format_resources` output for the same snapshot: a snapshot written by real Portage's writer is read back byte-identically by portuale's binary (`LLM/evidence/02.925/S2-format-oracle.md`). Try, with a Portage-shaped snapshot whose pid is alive:

```
$ EPREFIX=/tmp/e portuale portageq jobs
emerge[2455157]: 1 running, 3/5 done, 0 failed
  dev-libs/foo-1.0                              compile        12s  [CPU: 12.34s (2.10x), MaxMem: 1.20 GiB]
```

The S0 field/unit table is the spec; the 3.0.83 formatter is the oracle (S0's illustrative `(2.10x parallel)`/`1.2G` were approximations, corrected in that record). `mrg`'s own writer still publishes `tasks: []` (#951), so it has no task row to attach the object to yet; a live unprivileged run with `FEATURES="observability cgroup"` therefore changes nothing and fails nothing. Tests: `jobs_formats_resources_suffix`, `jobs_omits_resources_when_absent`.

### `ebuild digest`/`manifest` write Portage's ten Manifest hashes (backlog #941, S1)

`manifest-hashes` is no longer limited to BLAKE2B/SHA512: `digest`/`manifest` hash, verify and write exactly the ten names host Portage 3.0.83 accepts — `MD5 SHA1 SHA256 SHA512 RMD160 WHIRLPOOL BLAKE2B BLAKE2S SHA3_256 SHA3_512` (plus `size`) — through one shared `MANIFEST_HASH_NAMES` table in `portage-fetch`, uppercase-canonical and lowercase-tolerant like the Manifest read path. Unknown names warn on stderr and are dropped, never refused, matching the S0 `FOO256` oracle (rc 0). Live, on a thin scratch repo with `manifest-hashes = SHA256 WHIRLPOOL BLAKE2B SHA512`:

```
$ portuale ebuild .../p863digest-2.0.ebuild digest; echo $?
>>> Creating Manifest for .../p863digest
0
$ cat .../Manifest
DIST p863-a-1.0.tar.gz 16 BLAKE2B e4a6c71bdac6d1f850ee52db8fb7e8a419946cea8944cdb8e2bc554891bb7f7f47350453d273f9330a6ca40ef08328d753c4039d6e727c001042d07eddec1c8a SHA256 d4bfdabc54a64b1dd6132a00661da0df0db949f324053403d4d313ca86c85306 SHA512 cda63cd09129998d740bab585d0c8fbcc88008eab9e0d12e2e1fc4b0fb789bb78b450ca135b6cdd6471fa0163bbd705049a1548301bfda2fb2b08cf083b59588 WHIRLPOOL 34dffd4679edbf396d1a7a90ae21981d4a552899aefe9dceefd0591ca4866e636eb0d78c5aa556fd84366cf1831bb02318c2f01c0a9668e2409a6c1392417879
DIST p863-c-2.0.tar.gz 30 BLAKE2B b5b5273bee35f597ce71a4fce828a8e479ee818a82611ebcf8c92d5a2ceae7cbd9f20eb1b46fe682aabdbba85e1b26a6196b27abab61ac07c4108f1266be8490 SHA256 99394e0d927b0360a3ffa1eb531c6c97d87e6b24c1e9dadf89ef2ee43347b27d SHA512 d2c21aae71838cf3c23d2f9c975b307a22d64f96e456ebe3cffe19e0fa149e1e02c6a8772ca694b90e60176df5ae49742ac127d34b9a01c15fa7b9b8fb5ff5bd WHIRLPOOL b247c6c0928a12285c7b20b32ad377ec21e2db57875718570acec390d705e0762a75ae4f942ee1514a2d4c5e49ec8c2c0923e2f262a799872a2eb76cc71d8699
$ rm distdir/p863-c-2.0.tar.gz
$ portuale ebuild .../p863digest-2.0.ebuild fetch
 * p863-a-1.0.tar.gz BLAKE2B SHA256 SHA512 WHIRLPOOL size ;-) ... [ ok ]
 * p863-c-2.0.tar.gz BLAKE2B SHA256 SHA512 WHIRLPOOL size ;-) ... [ ok ]
```

The expected names are S0's host capture (`LLM/evidence/02.941/`, `host-digest-4hashes.Manifest.txt` and `host-digest-10hashes.Manifest.txt`; Portage `checksum.py` `hashfunc_map`/`get_valid_checksum_keys`), and the unknown-name rule is the S0 `FOO256` probe (rc 0, warning only). Tests: `hash_file_matches_known_digests` (all-ten `printf 'hello'` literals, commands in the docstring), `verify_digests_checks_every_manifest_hash_name` (file + streaming, lowercase, mismatch), `unsupported_hash_name_is_warned_and_dropped_never_refused`, and `manifest_written_with_new_hash_names_is_accepted_by_fetch` (round-trip through `fetch_src_uri`).

### `emerge --status` shows the running emerge jobs (backlog #930, S1)

`emerge --status` is the observability viewer the owner chose on 2026-12-01, not "portage's view of the world": it reads the same `<EPREFIX>/run/portage` snapshots as `portageq jobs` and prints that table (or the snapshot list under `--json`), with no new snapshot machinery and no scheduler/monitor edit. The idle case reproduces the S0 host capture byte-for-byte -- empty stdout, the hint on stderr, exit 1 (`LLM/evidence/02.930/status-idle.stdout` is 0 bytes, `status-idle.stderr` is 126 bytes including its newline; oracle `lib/_emerge/main.py:1294-1314` and `lib/_emerge/_observability.py:399-417`) -- while the `portageq jobs` reader rule stays exit 0 always. Combined with another action `--status` is ignored and the other action runs, pinned and documented in `mrg --help`; Portage refuses any two actions (`multiple_actions`), but portuale's dispatch already lets one action win, and a passive viewer must never swallow a resolving or destructive run. Live, in an empty EPREFIX (host FEATURES without `observability`):

```
$ EPREFIX=/tmp/e portuale emerge --status; echo rc=$?
Nothing to report. Note that emerge only publishes status when it is started with FEATURES="observability"; see make.conf(5).
rc=1
```

and with a snapshot whose `emerge_pid` is a running process (`/tmp/e/run/portage/emerge-<pid>.json`):

```
$ EPREFIX=/tmp/e portuale emerge --status; echo rc=$?
emerge[3529078]: 1 running, 3/5 done, 0 failed
  dev-libs/status-live-1.0                      compile        12s
rc=0
```

Tests: `status_shows_no_processes_when_idle` (the hint byte-for-byte; `--json` changes nothing on the hint path), `status_lists_a_live_snapshot` (fake run path, live pid, table, exit 0) and `status_is_ignored_when_another_action_is_given`.

### `portageq best_visible installed` holds back license-masked entries (backlog #931, arm a)

`best_visible installed` now applies the installed package's recorded `LICENSE`, as Portage's `Package._eval_visibility` keeps the license mask for installed packages while skipping KEYWORDS/PROPERTIES/RESTRICT. On the S0 root (whose `dev-libs/p862own-1.0` records `LICENSE=GPL-2`), `ACCEPT_LICENSE='-*' portuale portageq best_visible installed dev-libs/p862own` gives rc 1 and one empty line (it gave `dev-libs/p862own-1.0`, rc 0), while the default `ACCEPT_LICENSE` still answers `dev-libs/p862own-1.0`, rc 0 — the same bytes host Portage 3.0.83 gives. A matching `package.license` restores the package under `ACCEPT_LICENSE=-*`, and a `flag?` inside LICENSE is decided by the copy's recorded `USE`. The check is query-only: no merge list reads it. Test: `best_visible_installed_skips_license_masked`.

### `portageq match` and `best_visible` evaluate the atom's `[use]` deps (backlog #931, arm b)

`match` and `best_visible` now evaluate `USE` dependencies with the USE the rest of portuale already selects packages on — an installed copy's recorded vdb `USE` unioned with `IUSE`/`IUSE_EFFECTIVE` (the rule `best_installed_match` already applied to `has_version`), and a tree/binary candidate's resolver-resolved `USE` (`candidate_iuse_and_use`); no second parser or USE evaluator was added. On the S0 root (`dev-libs/blockusedeptarget-1.0` built without `wantblock`), `match 'dev-libs/blockusedeptarget[wantblock]'` gives rc 0 and zero bytes, `best_visible installed` and `best_visible ebuild` each give rc 1 and an empty line; with the copy's `USE=wantblock` (and `USE=wantblock` for the ebuild) all three print `dev-libs/blockusedeptarget-1.0`, rc 0 — the S0 shape and bytes. Plain `match '*/*'` is untouched (no use-deps ⇒ no vdb flag reads and no config load). Tests: `match_respects_use_deps`, `best_visible_respects_use_deps`.

### `portageq vdb_path` prefers the rw FUSE mount point (backlog #931, arm c)

`vdb_path` is mount-aware and still never prints a database file: it computes `<eroot>/var/db/pkg` and, when `/proc/self/mountinfo` shows that directory inside a rw `fuse`/`fuse.*` mount, answers with the directory re-rooted at the deepest such mount point (canonicalize, replace the prefix, `\040` unescaping). With a real transient `fuse-overlayfs` mount, ROOT=mount gives the mount-rooted VDB dir (Portage's leg-c1 baseline, byte for byte), ROOT=a symlink into the mount gives the same mount-rooted dir (the owner-decided preference for the mount point), and a plain ROOT is unchanged; a ro FUSE mount is not preferred and an unreadable mount table falls back to the directory. Never a database-file path (S5 rule kept). Test: `vdb_path_prefers_the_fuse_mountpoint`.

### `portageq jobs` is served over `emerge-<pid>.sock` even when the status file is gone (backlog #929, S1)

The observability writer now has a stream half: besides the `emerge-<pid>.json` status file, `Monitor` binds `emerge-<pid>.sock` and serves its current snapshot as one newline-delimited JSON line per connection — the exact framing the S7 reader's `read_socket` already speaks (`UnixStream::connect`, 0.5 s timeout, one `read_line`). The file keeps the indented, operator-readable form and the socket the compacted form, both rendered from the same `Json` value, so they cannot drift; the socket's lifecycle mirrors the file's: created at merge start, updated by every publish, removed by `Drop` on every exit path. A stale pid-qualified socket left by a crash is unlinked before bind, the run directory is 0755 and the file 0644, and any failure (an uncreatable run dir, an unbindable socket, an unwritable file) warns once and disables both transports while the merge continues. The reader is untouched. Live, on the fixture repo with a scratch `EPREFIX` (unprivileged), `mrg -j2 dev-libs/schedwait` under `FEATURES="observability"`:

```
$ EPREFIX=/tmp/opencode/929-live/eprefix portuale portageq jobs
emerge[398594]: 1 running, 0/1 done, 0 failed
  dev-libs/schedwait-1.0                        build           0s
$ rm .../emerge-398594.json          # kill the stale-file path mid-run
$ EPREFIX=/tmp/opencode/929-live/eprefix portuale portageq jobs
emerge[398594]: 1 running, 0/1 done, 0 failed
  dev-libs/schedwait-1.0                        build           0s
```

The second read can only come from the socket: the file is gone, and `jobs` tries the socket first. After `mrg` returns (rc 0) the run directory is empty — both files removed. Merge-path note: the socket's bind/serve/unlink sit outside `run_build_scheduler` (`pretend/merge_run.rs:114` and `:282` start the monitor before the scheduler calls at `emerge_build/source_merge.rs:65/79`; `Drop` runs after they return), and the scheduler-reached publishes are #951's write-only hooks, already covered by its glibc+bash merge with `FEATURES="observability"` off and on — so #929 needs no new L1. Tests: `sock_serves_one_snapshot_per_connection`, `sock_removed_at_close`, `unwritable_run_path_disables_once`, `jobs_reads_the_socket_row_while_the_file_is_missing`, and the end-to-end `source_merge_plan_publishes_a_socket_row_and_cleans_up` (the real `portageq jobs` binary, file deleted mid-run).

### `gemato` writes every Manifest through the one shared writer (backlog #943, S1)

`gemato create`/`update`/`qmanifest -g` no longer carry a Manifest writer of their own: the private `layout_hashes` (reading `metadata/layout.conf`), `entry_line` and `write_atomic` are gone from `gemato/create.rs` (57 lines deleted, 19 call-site lines added, net −38), and every write now goes through `portage-fetch::manifest_write` — `entry_line` for `MANIFEST`/`DATA`/`DIST`/legacy `EBUILD`/`MISC`/`AUX` lines (gemato escapes the path at the call site, because the shared renderer writes it as given), `write_atomic` for the queued bytes, and the re-exported `layout_hashes` for `qmanifest -g`. Caller-visible signatures and error texts are unchanged, and the shared `entry_line` is the same one `ManifestEntries::render` uses for `portuale ebuild digest`/`manifest`, so both owners render one line format. The only crate edge added is sestante→portage-fetch; there is still no portuale↔sestante edge.

Output bytes are unchanged. Replaying the S0 capture (`LLM/evidence/02.943/before.txt`) with the release binary reproduces every pinned block exactly: the flat `default` top Manifest, the `ebuild` nested `app/foo`/`eclass` Manifests and IGNORE set, the `old-ebuild` typed Manifest, the kept `DIST` line with `verify -k`'s `15 files checked`, and the `update` run (`4 Manifests written, 5 unchanged, 9 files hashed`, the same 5 findings before, `17 files checked` after, both rewritten nested Manifests). The new `gemato_create_matches_shared_writer_bytes` re-renders every byte of a two-distfile tree through the shared writer, so gemato's call sites and escaping cannot drift from it. `layout_hashes`' computability filter accepts exactly the ten names `bytes_hex_digest` accepted, so a repository's `manifest-hashes` resolves to the same list. Tests: `gemato_create_matches_shared_writer_bytes`, the 22-test `tests/gemato.rs` suite, `manifest_write`'s `write_atomic_keeps_bytes_verbatim_and_leaves_no_temp_file` and `layout_hashes_defaults_and_reads_layout_conf`.

### `ebuild digest` clear-signs the package Manifest only on an explicit `sign-manifests` (backlog #944, S1)

A repo whose `metadata/layout.conf` sets `sign-manifests = true` now writes the object host Portage's `egencache --update-manifests --sign-manifests=y` writes: the per-package `Manifest`, clear-signed inline (`-----BEGIN PGP SIGNED MESSAGE-----` / `Hash: SHA256`, no `.sig` sidecar), verifiable by plain `gpg --verify`, and with the cleartext body Portage's own `ebuild digest` wrote byte for byte on the pinned thick package. Signing stays a request: Portage's layout key defaults to true (`repository/config.py:1552`) for egencache, but its `digest` writes `mf.write(sign=False)` (`digestgen.py:201`, S0 control `LLM/evidence/02.944/ebuild-digest-unsigned-control.txt`), so an absent key keeps today's bytes and the thin/thick digest pins stay green. The signer is Portage's argv shape (`PORTAGE_GPG_SIGNING_COMMAND`, `cnf/make.globals:153`) — the system `gpg`, SHA256 clearsign, `PORTAGE_GPG_KEY` as `--default-key`, `PORTAGE_GPG_DIR` as `--homedir` — with a relative keyring directory resolved against the repo root rather than the caller's cwd, and no new crypto dependency. A signed Manifest is read, not rejected: `read_existing` drops the armor by Portage's `_strip_sig` rule, and the re-sign rule is Portage's `_check_sig_key` (same key + same entries leaves the file byte-identical; a different key or changed entries re-signs). Live: real Portage 3.0.83 read a portuale-signed Manifest and verified its DIST line (`LLM/evidence/02.944/portage-cross-read.txt`), and the pmtest pin holds the bytes host egencache wrote (`2pmtest/fixtures/manifest-signed/`, public half of the test key only; capture `LLM/evidence/02.944/pmtest-pin-capture.txt`). With `sign-manifests = true` and no key, `digest` exits 1 before writing anything and names both variables.

```
$ python3 -m pytest pytests-contract-suite -q -k 'signed_manifest or portage_signed or digest_signs'
3 passed, 358 deselected
```

Tests: `digest_unsigned_is_byte_identical_without_the_key`, `digest_signs_and_portage_verifies` (host `gpg --verify`, skipped with a note when gpg is missing), `digest_without_a_key_fails_with_an_actionable_message`, `digest_resolves_a_relative_keyring_against_the_repo_not_the_cwd`; pmtest `test_signed_manifest_bytes_portage_wrote_verify_with_the_pinned_key`, `test_ebuild_fetch_reads_a_portage_signed_manifest`, `test_ebuild_digest_signs_the_manifest_portages_shape`.

### `portageq available_eclasses`/`eclass_path` honour `eclass-overrides` (backlog #928, S1)

`repos.conf`'s `eclass-overrides` is now modelled: `RepoConfig.eclass_overrides` holds the named repos' locations in declaration order (unknown names silently dropped, like unknown masters), and the eclass lookups search `repo_eclass_chain` — masters, the repo itself, then the overrides appended so an override wins over the repo's own copy (Portage `repository/config.py:1266-1296`, `eclass_locations`; non-transitive per the owner decision recorded in the code note). The override chain is passed as a function argument: `available_eclasses`/`eclass_path` take `repo_eclass_chain`, while `license_path` and the md5 validator stay on the plain `repo_tree_chain`, so an override can never leak into license lookups (an override that shadows an eclass still resolves the license from the master copy). S0 `LLM/evidence/02.928/before.txt` recorded the un-overridden answers; the pins replay them with an override configured and flipped. Tests: `eclass_path_prefers_the_override`, `available_eclasses_includes_override` (plus parse/resolution unit pins, override via name and alias).

### `ebuild` honours `EBUILD_DEFAULT_OPTS` (backlog #949, S1)

The `ebuild` CLI now prepends `EBUILD_DEFAULT_OPTS` before parsing: `prepend_default_opts` splits the variable POSIX-shell-style (inline splitter, no new dependency) and puts its tokens first, so explicit argv always wins; a raw `--ignore-default-opts` anywhere drops the variable outright (first-parse-only — a variable-held `--ignore-default-opts` does not self-suppress); a variable-held `--version` is absorbed and never fires, while a variable-held `--help` fires through `wants_help` on the combined argv (Portage `bin/ebuild:89-93,108-115` two-parse shape). A variable-held token is never re-expanded (recursion guard). `emerge`/`mrg` argv handling is untouched. S0 legs in `LLM/evidence/02.949/` (bare, `--skip-manifest` in the variable, quoted values, blanks, bad option, the ignore flag, and portuale's ignored env) pin the shapes. Tests: `default_opts_are_prepended`, `default_opts_help_inside_variable_fires`, `default_opts_never_reexpand` and the ignore-flag/empty-var pins.

### md5 validator and `repo_tree_chain` share one chain function (backlog #927, S1)

The validator's private "masters then the repo" copy is gone: `entry_is_valid` calls `repo_tree_chain_from_parts`, the single implementation in `repo_config.rs` (non-transitive — masters of masters are never followed — documented on the shared function), and `find_license_path` keeps its own priority order untouched. No behaviour change: the S0 accept/reject capture replays identically, pinned by `md5_chain_uses_the_shared_order` (shared-order equality, repo-shadows-masters, later-master-wins, grandmaster-never-consulted). Resolver-metadata validation rides this path, so the gate is the L0 bed: run `l0-20261202T165023Z`, 120 probes, 91 clean, 104 explained, **0 unexplained**, rc 0 — graded through the `portuale-bed` frozen binary (sha256 `27052073…`, the `805f9e12` tree; the `pm.json` version label names the registry's main checkout, not the graded bytes). Full pmtest suite green the same day (5191 passed, rc 0, nothing to bless). Honest note: the run's `repo_pins_match_file` is false (container buildovl differs from `repo-pins.txt`); both managers ran against the same in-container repos, so it cannot favour either side, and the gentoo timestamp matches the pin.

### sestante unit tests leave no scratch dirs behind (backlog #954, S1)

S0 (`TMPDIR=/tmp/s0954 cargo test --release --no-fail-fast`) left 43 directories: all pid-keyed `sestante-{setup,run,finish}-unit-*` / `sestante-setup-real-*` catalyst fixture helpers (remove-at-start, no remove-at-end), plus the previously-clean `qcheck`/`euse`/`sync-unit` helpers that leak on panic. S1 routes every test site through `portage-util::TempDir` (new dev-dependency, no product edge): the helpers return the guard instead of a `PathBuf`, so cleanup is compile-enforced and panic-safe, with the old names kept as tags. Product temp paths stay with recorded reasons (`qmanifest` passphrase file removed on every `Result` path; `sync::Keyring`/`gemato::sig::Env` homes removed in `Drop`; `eixsource` scratch removed before and after; the `catalyst_prepare` negative path is never created). Retention: always-remove, including on failure — keep-on-failure would reintroduce leftovers exactly when tests fail. The `TempDir` drop-on-unwind contract was already pinned in `portage-util`. Recount after S1 on the same dedicated dir: 0 leftovers with the full suite green. Residue filed as #956 (the `redb` pipe test's stale `+24` socket-overhead estimate, exposed only by a long dedicated `TMPDIR`).

### `portageq pquery --repo` searches that repo only (backlog #953, S1)

`--repo <name>` (and `--repo=<name>`) scopes the candidate search to the named repo: the owning repo's versions list, a repo without the package is the silent rc-0 miss, and a conflicting atom `::other` is a miss, not an error; with no atom the flag scopes the full listing. The resolved config still comes from the full repo set first, like Portage's pre-filter `RootConfig` (a non-main `--repo` otherwise loses the main repo). An unknown `--repo` ends 1 with no stdout and names the repo on stderr — host Portage 3.0.83 has no designed text on that path (S0 leg 4: an unhandled `KeyError` traceback), so the message follows the charter's error-message property instead of copying the crash. S0: 10 legs over a two-repo scratch root (`LLM/evidence/02.953/`); 7 tests mirror legs 2–10. A bare `--repo` with no value exits 2 and never reaches atom parsing (previously it died with `Invalid atom`).

### The held-redb merge test judges the socket fallback by the real path (backlog #956, S1)

The test that keeps `mrg`'s phase-side `has_version`/`best_version` queries on the parent's `PORTUALE_VDB_IPC` pipe now judges the `/tmp` fallback against the directory name the server actually built, not a hand-kept overhead. The old assertion said a socket "fits" whenever `TMPDIR` plus 24 bytes stayed within `sun_path`; the real child name `portuale-vdb-ipc-<pid>-<nanos>` costs about 47 bytes with a 7-digit pid, so a `TMPDIR` landing in that gap (the 30-byte dedicated dir of #954's leftover counting) took a correct `/tmp` fallback and the test called it a bug. S0 reproduced exactly that red (`TMPDIR was skipped although the path fits: ipc=/tmp/portuale-vdb-ipc-…/s`), and the assertion now rebuilds `sock` plus that run's own directory name and requires it to overflow `vdb_ipc::MAX_SOCKET_PATH`, which is exact for the pid and timestamp in play. The mutation check (force `Server::start` to `/tmp` always) turns the test red on a fitting `TMPDIR`, the restored code is green on both the dedicated and the default `TMPDIR`, and `MAX_SOCKET_PATH` is now `pub(crate)` so no literal `107` remains in the test.

### A thick package tree is verified against its Manifest before any phase (backlog #947, S1+S2)

Every route that reads a package directory now verifies it against the package Manifest with GLEP 74 rules 1-3, whatever `FEATURES` says: a listed file that is missing or differs in size/hash fails, a present file that the Manifest does not list fails (`MISC` included), and a thick directory with no Manifest fails with the fix named (`ebuild <file> manifest`, or `thin-manifests = true`). Dot names are skipped, `IGNORE` entries succeed, and thin repositories (and `use-manifests = false` ones) are skipped because their Manifests are not supposed to list tree files. The check shares the Manifest hasher (`verify_digests`) and the digest writer's file enumeration, so what `ebuild digest` writes is exactly what the check accepts. It runs at two lexical sites: the `ebuild` applet before its command loop (routes `Phase`, `Standalone`, `Merge`, `Package`, `Instprep`, `Fetch`/`Fetchall`, `Nofetch`), and `check_source_build` from every source-build funnel (`build_one_source_entry`, `merge_one_source_entry`, `run_buildpkgonly`); binary/image merges never pass through them and are unchecked. On this host the cost is zero (both repositories are thin); measured warm on the installed set it would be 0.231 s for 2181 packages, median 0.077 ms, max 3 ms for glibc. The four deliberate departures from Portage 3.0.83 (unlisted `MISC`, non-strict is not warn-only, a missing Manifest fails, `clean`/`qmerge`/`unmerge` skip) are recorded as Q35 in `LLM/portage-quirks.md`. Fixtures follow `::gentoo`: the shared repos are thin, and one dedicated thick repo (`fixtures/thickmanifest`) carries real Manifests for the abort and control cases. Residue: the up-front `pkg_pretend` pass still precedes the guard (#957).

### `FEATURES=digest` rewrites the Manifest before the tree check (backlog #948, S1)

With `digest` in the resolved `FEATURES` every seam that runs #947's tree check first rewrites the package Manifest from the files on disk, without `--force`, so an existing same-size `DIST` entry stands (02.863 D2). The step lives at #947's two lexical call sites — the `ebuild` applet's route list and `check_source_build` for the three source-build funnels — and a rewrite failure is not an abort: the check then reports what is still wrong, so the phase never runs on a file the verification rejected. `run_digest` was split into `DigestArgs` + `digest_package` with the old function as a thin wrapper, so `ebuild digest` is byte-identical. Feature off writes nothing (pinned by bytes, not output text), and `--skip-manifest` skips both the refresh and the check. Seven Rust cases cover the stale EBUILD, a new AUX entry, the kept same-size DIST, the feature-off bytes, one run per command list, `--skip-manifest`, and the source-merge funnel; pmtest pins the refreshed-then-phase shape.

### The depclean keeps-check reads the same live overlay as `--depclean` (backlog #950, S1+S2)

`depclean_kept` no longer answers from the recorded vdb snapshot: `repos`, `dynamic_deps` and `ignore_built_slot_operator_deps` thread from the five callers through `RemovalOrphansArgs`/`PlanRemovals`/`kept_by_depclean` into `depclean_cleanlist`, so the keeps-check sees a no-revbump `RDEPEND` addition exactly as `emerge --depclean` does. S0 reproduced the divergence on a scratch root: `--depclean` kept the provider through the consumer's live dependency while the blocker plan unmerged provider and victim; with the fix the plan refuses (as Portage does) instead of unmerging what a depclean keeps. The `portage-world` path has no flag source and documents the dispatch default (overlay on) at its boundary; the solver bridge re-discovers the same repos it already built for the lazy view. Cost measured warm: +1% on the blocker pretend, +18% on `mrg --plan-world` (+7 ms), under the 20% gate. One pin moved for the right reason: `p844bd`'s live ebuild carries no dependencies, so with the overlay `p573virt` is removable-side (Portage's `--depclean` lists it too) — recorded per shape. Rust 1571/0, pmtest pin red-to-green, merge gate green on sqlite and redb.

### The VDB records `PKGUSE` from the user `package.use` (backlog #955, S1+S2)

A source build now writes `build-info/PKGUSE` (and so `/var/db/pkg/<cpv>/PKGUSE`, and the binpkg metadata) holding the user `package.use` tokens that matched the package, in Portage's order: atom specificity, `*/*` folded into global USE and never listed, `USE_EXPAND` expanded (`PYTHON_TARGETS: python3_13` → `python_targets_python3_13`), negations kept verbatim. `PhaseUse::pkg_use` carries the value computed by the caller with the one atom matcher (`user_package_use_tokens`), `phase_environ_pkg` exports it next to `IUSE_EFFECTIVE`, the standalone E7 path computes it from the standalone config (replacing any env value, since `PKGUSE` is blacklisted), and the binary path deliberately passes an empty value. S0 captured Portage 3.0.83's exact file (`aflag -beta python_targets_python3_13 gamma`) and `enalyze analyze pkguse` on both roots; the pmtest pin asserts the VDB file and the standalone `build-info/PKGUSE` equal it. No other phase-env key changed.

### The installed-db `portageq` commands answer over the redb IPC pipe (backlog #926, S2+S3+S4)

`match`, `mass_best_version`, `contents`, `owners`, `list_preserved_libs`, `metadata installed`, `best_visible installed`, `mass_best_visible installed` and `expand_virtual` no longer exit 4 while `mrg` holds the redb file. An `IpcDb: InstalledDb` forwards exactly the trait reads those commands reach over the v2 pipe (one op per method, `generation` fresh on every call) and answers every other method, writes included, with a local `Invalid` naming it, so no write request exists; every command then runs its normal code unchanged, which is why the held-redb output equals the files backend byte for byte, USE and LICENSE filters included. Setting 1 registers it for the inherited `PORTUALE_VDB_IPC`; setting 2 lets an operator shell outside `mrg` find the socket through `<redb>.ipc` (temp+rename, 0600, removed on drop and swept when stale) under trust rules — regular/real path, same euid, no group/world write — with one bounded probe telling live from stale, and an old or stale pointer keeping exit 4 with a line naming the file and the fix. S0b captured the under-`mrg` refusal (no surveyed program calls these commands today, so setting 1 has no pmtest pin on a fictional caller); pmtest pins seven groups of the operator path against the files backend with a vacuity control, and the merge gate is green on sqlite and redb.

## sestante batch 882–921 (backlogs #882–#902, #912, #914, #921; #917 withdrawn)

Twenty easy sestante slices landed on one branch, each with its report in `LLM/reports/sestante-*.md`. The q* applets answer `-V`/`--version` with `<applet> (sestante) <version>` on stdout, exit 0 (owner decision 2026-12-03; portage-utils 0.97.1 prints its own banner, so this is a deliberate difference, not parity), and `qlist -D` is "not an option" (the original only has a stray `D` in its flag string that prints usage, exit 1). Every equery module honours `--json` (owner's Option A: pure row objects, `has --package` as `{"var","value"}`, `meta` reusing the `epkginfo` object, one object per `depgraph` node) with a backend-agreement test; gentoolkit 0.8.2 has no `--json` at all, so the shapes are sestante's own contract. dispatch-conf keeps append-only logs, 0600 merge scratch under `umask 077`, stale-tmp cleanup, data-driven SELinux label copy, resume-as-is of a pre-existing merged file, a `# `-prefixed `cvs_only`, the log opened before the archive write, and seven pinned test gaps. gemato `hash` reads stdin by default and renders `STDIN - <size> <hash>` rows, `-H` is required (argparse usage error without it, like gemato 20.15), `-p default` requires `-H`, `-j` must be a positive integer, `-C` takes gz/bz2/xz/lzma via the system tools with per-format round-trip pins, `openpgp-verify` accepts `--no-require-all-good` and detached-stdin data, a `DIST` line with `/` is a syntax error while a zero-checksum entry verifies by size (both matching gemato), and the output/help/exit-status table records each deliberate difference (failed write stays exit 2, sub-directory `update` stays refused). `files -f conf` resolves the live `CONFIG_PROTECT`/`MASK` cascade read-only (host byte-identical), `equery -h <module>` dispatches module help, and the shared `format::expand` prints `<BAD:VAR>` inline with rc 0 while dropping a lone `%`/bare opener (two upstream quirks deliberately not copied). Try: `sestante qlist -V` prints `qlist (sestante) 300.83.0` and exits 0; `sestante equery --root=/ --json has USE nls` prints only row objects. `qmerge` itself is withdrawn by owner decision (`emerge --usepkgonly` covers it, #917); the merge-path items #915–#916, #918–#919 stay open, as do #883's `-U` field limit, #900's sub-directory question, and the new residues #965 (`%{SL}` prefix matching, `BUILDID`) and the dispatch-conf pre-apply decision (#889, out of this batch's list).
### The v2 pipe refuses client values that leave the VDB (#962)

The installed-DB pipe no longer hands a client-supplied `cpv`, `category` or `name` straight to a VDB backend that joins it onto a path. `component` rejects empty, `.`, `..`, `/` and NUL in one path component; `entry_key` keeps the old slashless-cpv answer and validates both halves of `category/pf`; `vdb_err` rewraps a backend `Error::Invalid` under the single `invalid request: ` token, so the client can tell a bad request from a lost server. The v1 `match` protocol is untouched. This is hardening for the read path, not a new health property; it is checked by `cargo test --release -p portuale vdb_ipc` (the refusal matrix, the valid/slashless pin and the loopback test) and the red-first mutation of `component`/`vdb_err`. Evidence: `LLM/evidence/02.959/t1-fields.txt`.

### The operator-shell pointer is trusted before it is read (#963)

`follow_pointer` now stats `<redb>.ipc` first: a missing pointer is still `Absent`, a dangling symlink becomes `Refused("… is not a regular file …")`, and an empty but group/world-writable pointer is refused by its mode instead of reaching the empty-socket message. Every existing `Refused` text is byte-identical; only the order moved. `IpcDb::failure` now matches the one `invalid request: ` token, not the substring `invalid` in a path or OS message. Checked by `cargo test --release -p portuale -- pointer operator_shell vdb_ipc failure_matches` (16 passed, including the four pre-existing pointer tests) and the `failure -> contains("invalid")` mutation.

### has_version and best_version answer over the operator-shell pointer (#960)

The operator-shell test compared the nine installed-db commands but never `has_version`/`best_version`, which reach the same registered `IpcDb` through `best_installed_match`. Their rows (present, absent and USE-filtered) now compare the pointer path with the files backend, plus a not-vacuous assertion that the files backend finds the installed package. Liveness was proved by making `IpcDb::category_entries` return nothing and moving the new rows first: the test failed naming `["has_version", "dev-libs/p862own"]`. Checked by `cargo test --release -p portuale operator_shell_follows_the_pointer`; the pin is in `crates/portuale/src/portageq/tests/mod.rs`.

### --buildpkgonly refreshes the Manifest with the entry's resolved FEATURES (#961)

`--buildpkgonly` reads the entry's resolved `FEATURES` once from `build_env` and uses that binding for both the binpkg-affecting options and the tree check; `PackageOptions` keeps no `FEATURES` string, so the second lookup had no source of its own. A failed Manifest refresh is now named as a warning on exactly one channel: the leading error line when the tree check also fails, stderr when the tree passes. The tree check still decides pass/fail. Checked by `cargo test --release -p portuale manifest emerge_build` (the unwritable-Manifest test leads with the warning) and the merge-path gate: `sys-libs/glibc` 2.43-r4 and `app-shells/bash` 5.3_p20-r1 merged 2/2 with 0 hard / 0 unexplained on the first merge, the re-merge and the redb re-merge, 0 health failures. Evidence: `LLM/evidence/02.959/t5-run-wide.txt`, `t5-glibc.log`, `t5-bash.log`, `merge-gate-batch-959-964-872.md`.

### Portage's equal-specificity package.use order is a quirk, not the rule (#959, Q36)

Portage 3.0.83 makes the first file line win when two matching `package.use` atoms have equal specificity (`ordered_by_atom_specificity` reverses the ties before `getPUSE` flattens them). `portage(5)` describes sequential application, with `-*` to remove earlier assignments, so a later line should win; the Devmanual is silent on user `package.use` order. portuale's stable sort keeps file order, which is the documented meaning and warns the user about nothing surprising. The owner closed #959 on 2026-12-03 and the behaviour is recorded as Q36; no code changed. Evidence: `LLM/evidence/02.959/t6-probe.txt` (both line orders, host argv and output).

### No command that reaches portage-world takes --dynamic-deps (#964, CLOSED)

The blocker keeps-check's hardcoded `(true, false)` is accurate: `portage-world` is reached only by `mrg --check-world` and `mrg --plan-world`, and neither parses `--dynamic-deps` or `--ignore-built-slot-operator-deps`; only the emerge path does, and it never builds `portage_world::Options`. There is no dispatcher value to thread. #964 is CLOSED on the owner decision of 2026-12-03 with the four greps in `LLM/evidence/02.959/t4-no-flag.txt`; adding the two flags to `mrg` would be a new entry.

### equery depends -a, has/hasuse tree search and eshowkw options (#872, #909, #910, #913)

`equery depends -a` now takes the tree versions first and the installed-only ones after, tree copy winning on a shared cpv, with masked versions included and one shared `FIELDS`/parse/collect walk. `equery has`/`hasuse -I/-p/-o` search the installed packages plus the main tree and overlays through the same `list_tree` selection that `equery list` uses; `-I` hides installed cpvs, `-p`/`-o` filter rows, and the filtered-match exit quirk is pinned. `eshowkw -A/-T/-B` and `-v` follow the captured gentoolkit 3.0.83 layout, with `-C` forcing colour and `equery keywords` inheriting the same path; default output is byte-identical. These are companion-tool features (premise n/a), checked by `cargo test --release -p sestante` (659 passed) and the captures `LLM/evidence/02.959/t8-capture.txt`, `t9-capture.txt`, `t10-capture.txt`; the remaining #911 and the new #967 stay open (#912 and #914 landed on `sestante/backlog-882-921`).
\n
## 09.889 #903 — the profile reader reads the make.conf/ directory shape

`load_scalar_layers` accepts `etc/portage/make.conf` as a file or a directory: a directory reads every `recursive_config_files` entry in order with one shared expansion map, so the last file wins and `${VAR}` expands across files (Portage `config.py:404-417`). `euse::make_conf_files` shares the walk, the stale warning is gone, and `emerge --info` on a scratch config root shows a variable set only in `make.conf/10-b` (pmtest `test_emerge_info_reads_make_conf_directory`).

## 09.889 #889 — dispatch-conf pre-applies the auto rules

Interactive mode runs `process` first and prompts only on `"pending"`; one pending update per target survives because `newest_only` deletes the older `._cfg`/`._mrg` files up front (D10, skipped for `--list` and dry runs). Identical, CVS-only and trivially-different updates resolve silently, exactly like `--auto`.

## 09.889 #896 — gemato signs under -K and accepts -k alone and -S

`Env::clearsign` signs under the environment's own `GNUPGHOME` (an `Env` built once per run from `-K`, `Env::new(None)` for the system keyring); `-k` without `-s` is accepted; `-S` suppresses the old warning via `drop_signature`.

## 09.889 #897 — gemato keeps the top-level signature

`Config.sign` is `Keep`/`With`/`Drop` decided by the pure `want_signature` (gemato `manifest.py:457-476`): an unsigned tree stays unsigned, a failed sign writes nothing because signing happens while the tree is planned in memory, `-S` drops with a notice.

## 09.889 #895 — gemato refreshes imported keys over WKD and the keyserver

`verify`/`openpgp-verify*` refresh the `-K` keyring unless `-R`: WKD first through host `curl` (D2), the keyserver only when WKD did not find every key, `http_proxy` in gpg's environment, `--timeout` reaching curl only; extra or missing keyserver keys fail the command. All offline, stubbed `curl`/`gpg` on `PATH`.

## 09.889 #894 — gemato gpg-wrap runs a command under the -K keyring

`gpg-wrap -K FILE [-R] ... -- argv` builds the keyring, refreshes unless `-R`, and spawns the child with `GNUPGHOME` set; the status is the child's code, `128 + signal` on signal (D9, gemato exits `256-sig`), 127 when the child cannot start. `Env`'s `Drop` removes the keyring.

## 09.889 #904 — emirrordist module split plus option and table parity

`emirrordist.rs` became `emirrordist/{mod,opts,check,logs}.rs` with no behaviour change first; then `--mirror` (comparison stays the default, decided), `--version`, `EMIRRORDIST_DEFAULT_OPTS`, the exact writable-distfiles message, the default-repo rule, config-root/repositories-configuration, strict-manifests and directory-form whitelist.

## 09.889 #905 — emirrordist scheduled deletion and recycle expiry with databases

Line-oriented `# sestante emirrordist db 1` files (D3, atomic temp+rename, dry runs never write, foreign files refused untouched): unused files scheduled then deleted after the delay, wanted files dropped from the db, recycle expiry strictly after 60 days inside `--recycle-dir`, name-to-cpv distfiles db, atomic scheduled-deletion log. The clock is the shared `args::now` helper.

## 09.889 #906 — emirrordist cpv-annotated logs and summary counters

Failure lines carry `cpv<TAB>file<TAB>msg` when `--distfiles-db` is present (bare names otherwise, decided); `-v`/`-vv` raise stderr detail with stdout unchanged; the five `MirrorDistTask` counters are pinned; `--verify-existing-digest` stays accepted-and-always-done.

## 09.889 #907 — emirrordist fetches missing distfiles from mirrors and URIs

Filesystem mirrors, then `mirror://`/plain URIs with the verbatim emirrordist `wget` line, `--tries` bound, seeded deterministic mirror order, temp-file digest check, atomic rename into the layout with hardlinks, fetch logs kept only on failure, `RESTRICT=fetch` never fetched, `RESTRICT=mirror` needing an exemption, parallel `-j` with the load gate, dry runs fetching nothing, unsafe names refused.

## 09.889 #908 — emirrordist content-hash layout with a content database

`content-hash ALGO CUTOFFS` layout parsed (without `--content-db` it is an error), fetched files landing under their digest path with both `ContentDb` directions in sync, `--distfiles-local` as the copy fast path, `--symlinks` linking after fetch.

## 09.889 #911 — equery list -b shows packages without a binary

`-b/--binpkgs-missing` lists installed packages whose cpv is absent from the `$PKGDIR` index, after the query matched (gentoolkit `list_.py:113-124,189-194`): installed-only, overriding `-p`/`-o`/`-I`, rc 0 when the filter empties. One shared `binpkgs` reader, no second `Packages` index.

## 09.889 #915 — portuale exposes the merge and quickpkg seam as a library

`crates/portuale/src/lib.rs` carries the modules, `main` stays thin, and only what T17 needs is public: `quickpkg_from_vdb`, `QuickpkgFromVdbArgs` with public fields, `PackageOptions`, `package_options_from_env`. The glibc+bash test merges and all three L1 bed variants are green (`LLM/evidence/merge-gate-sestante-889-residues.md`).

## 09.889 #916 — qpkg and quickpkg build a binpkg from the VDB

`qpkg ATOM` (and `world`) builds through `quickpkg_from_vdb` into `$PKGDIR` with the index written, CONFIG_PROTECT excluded unless kept, missing files reported and skipped, `-p` unchanged, nothing matched is rc 1 with nothing written; `quickpkg` offers Portage's command line over the same build (D7).

## 09.889 #920 — qlop -r lists the running merges

`running_atoms` probes `<root>/proc` both ways from `qlop.c` (sandbox title, build-log fd link) and `-r` joins the atoms to the log's unfinished merges (10-day cut-off, newest first, ETA unknown); no `/proc` falls back to the log with the original's warnings. `genlop -c` keeps its lenient probe.

## 09.889 #922 — qlist -k lists binpkgs and -t lists the tree

`binpkg_rows` over the shared `binpkgs` reader and `tree_rows` over the tree, in the `-I` row shapes with `-k`/`-t` differences pinned; `-k` and `-t` conflict with the captured error.

## 09.889 #965 — sestante -F resolves keyword prefixes and BUILDID

The shared expander matches `%{...}` names by prefix in canonical order and knows `BUILDID` (portage-utils `atom_format_r`); `qlist -k` fills the id from the index. Over-long keywords stay `<BAD:...>`.

## 09.889 #967 — equery depends prints the real location for tree-only rows

`-F $location` uses the shared `Location` letters (`I--` installed, `-P-` portage tree, `--O` overlay) for tree candidates instead of the hardcoded `I--`.

## 02.957-958-966 — a tree check before `pkg_pretend`, and a stale-pointer test that means it

`pretend_one_entry` now runs `check_tree_digests` on the package directory before the pretend chain, so a thick package whose `.ebuild` fails its Manifest is refused before bash sources it (GLEP 74 "File verification"); the `FEATURES=digest` case is left to the build funnel, which refreshes and then checks, so a pretend never writes the tree, and binary entries never reach the function (structural). The same slice splits `Unreadable` out of `Missing`: a listed file that cannot be read, or is not a regular file, is named with the I/O reason instead of "listed in the Manifest but missing" (tested with a `/proc/self/mem` symlink and an `ELOOP` pair, not vacuous as root), while a truly absent file keeps the old wording. `stale_pointer_says_so` now keeps the socket directory alive and fails when the `is stale: its socket` text changes, and the new `pointer_to_a_removed_socket_dir_says_so` pins the distinct directory message; #958 is WITHDRAWN by owner decision, the orphan keeps-check's consumer half reading the vdb record on purpose. Gates: fmt clean, clippy 0 warnings, 89 workspace suites / 4736 tests green, contract suite 5207 passed (one parallel-only mutation-harness race on the shared `fixtures/var/cache/edb/mtimedb`, reproduced with a synthetic writer and green serially), source merges of `sys-libs/glibc` (2.43-r2 → r4, its real `pkg_pretend` runs after the check) and `app-shells/bash` (5.3_p15 → r1) green, and the L0 resolver bed unchanged at 0 unexplainables over 120 probes.

## 02.977 #977 — the resolver progress event on `PORTUALE_EVENT_FD`

With `PORTUALE_EVENT_FD` naming an inherited descriptor, `emerge` writes one `{"ev":"progress",…}` line per changed snapshot at most every 250 ms, carrying `phase` (`index`/`resolve`/`order`), cumulative `nodes`/`deps`, `restarts`/`max_restarts` and `elapsed_ms`, plus a final line on every exit path. The counters cost at most 0.35% user-space instructions (medians +0.02%/+0.03%, gate 1%) and nothing when the variable is absent: no allocation, no timer thread, byte-identical stdout and stderr. `EventSink::from_env` is the first statement of `run()`, removes the variable and sets `FD_CLOEXEC`; a real merge's phase environment, its open descriptors and the VDB `environment.bz2` never see either, while the pipe still receives the event. The pmtest contract compares two pretend runs byte for byte and pins the line shape.

## 02.984 #984 — the world-check mutants read their own copy of the tree

`check-world-mutants.py` copies the source tree once into `work/base` and runs the original check, the clean copy and every mutant from it, so a test that seeds `fixtures/var/cache/edb/mtimedb` while the harness compares copies cannot invent or mask a finding (charter property 1: only the mutation may make a finding). The original check still runs on that base copy (`run()`'s first `check`), the clean-copy comparison still guards it, and a `finally` sweeps the copies the run made while leaving the caller's own entries; `test_a_source_change_after_the_base_copy_reaches_no_mutant` is the deterministic proof (red `['~ var/cache/edb/mtimedb'] == []`), with the cleanup pinned by `test_no_copy_is_left_behind_on_error` and `test_a_copy_that_fails_halfway_is_swept`. Three parallel suite runs passed 5212 with 0 failures after the change; the baseline is one clean serial run today against two observed failures on main, so the red-first test, not the three runs, is the proof.

## #986 — a failed build under `--keep-going` no longer drops the plan's independent packages

When a build fails under `--keep-going`, the packages that can no longer be built are dropped and the rest continue. The drop used to follow `required_by` through every row of the plan, and a plan for `@world` holds the installed packages the deep walk touched. In the fs-test run `2026-12-04T10:00:07-00:00` the plan had 2229 rows, 2197 of them already installed; `llvm-runtimes/openmp` failed, its installed parents (`portage-utils`, `llama-cpp`, …) carried the failure to 2066 rows, and the 28 unrelated upgrades still to build were dropped, so portuale stopped after 4 of 36 packages while Portage continued and dropped none. The propagation now follows only rows that merge, and a dependent stays when every atom it has on the failed package is met by the copy that remains installed (`met_by_installed_copy`, version only), the rule of Portage's `_resume_depgraph`. Three tests pin it: an installed row between the failed package and an unrelated one (`run_merge_loop` and `run_build_scheduler`, the second red without the fix for the stated reason), and an upgrade 1 → 2 whose dependents need `>=1` (kept) and `>=2` (dropped). Correction 2026-12-05: slot, sub-slot, USE-dep and repo comparison shipped in #987 (`met_by_installed_copy` now asks `best_installed_match` per edge; `test_emerge_keep_going_resume_checks_the_installed_copy_fully` plus the `tests/resume.rs` cases), so dependents whose installed copy does not fully meet the atom are dropped with the notice. The replayed plan (`plan.json`) caveat stands: it was taken after four packages had merged, so the 32 rows are not the 36 of the run.

## 02.980 #980 — a `^C` or `SIGTERM` never leaves a package half on disk

A signal no longer stops portuale halfway through writing a package into `$ROOT` or removing one from it. The merge holds a process-wide critical section from the first file copied through the replace loop's same-slot unmerge, `publish_merged_entry` and the package's world record; `emerge -C`, `--depclean`, `--prune`/`--clean` and the post-merge auto-clean take one section per package around `unmerge_one_installed`. When the signal arrives the watcher first marks the run signalled and then waits for the last open section to close, so the package is whole (files, VDB entry, world entry) or wholly gone before the process exits 128+N; a section opened inside another one on the same thread never waits, which keeps the replace loop from deadlocking. There is no time limit inside a section by owner decision, so a hung `pkg_prerm`/`pkg_postrm` keeps the run alive and a second signal does not shorten the wait. What a signal still skips is the `pkg_postinst` of the package whose section was open — on disk and in world, but its postinst never ran — and every later package, as before.

The red was deterministic, not a race: with a 200-file v1 and a 20,000-file v2, the signal on the first `v2-*` file left a VDB entry whose files were missing, and the removal tests died with rc -2 leaving an entry whose files were gone; four plain pre-fix runs of the world test failed on the same assertion because the watcher exited in microseconds after the section dropped while the world write still needed a database commit. The signal handler is installed with `SA_RESTART` so a signal interrupting the in-process copy cannot turn into an I/O error that aborts the merge (Python/PEP 475 gives Portage the same behaviour). Five contract tests cover the copy, the binary merge, `pkg_preinst`, `-C` and `--depclean`; the unit tests inject a private gate and a private live-map and start the watcher on a thread, so the crate's parallel test binary never installs the real handler. Gates: workspace 4755 green, contract suite 5219 passed, glibc+bash merge gate green on a fresh binpkg set and on the re-merge, L0 resolver 120 probes with 0 violations, standard L1 18/18. Residue: #990 — correction 2026-12-05: Portage 3.0.83 records nothing after a failed `pkg_postinst` either (capture `LLM/evidence/02.990/s0.md`), so there was no divergence to close; #990 closed as decided parity, no behaviour change.

## 02.981 #981 and #976 — one shared `emerge` command line, and the agent's closed allowlist

`crates/portage-emerge-args` now owns `emerge`'s option surface and tokeniser: 145 rows (119 implemented plus the 26 recognized-only rows of the old `emerge_options.rs`), `parse` for what portuale runs and `parse_recognized` for what Portage knows, both std-only. portuale's `parse_emerge_args` consumes the tokens and keeps every old byte: a 408-row golden table (12 rows blessed on the old parser before the rewrite, none edited) pins bundles, optional values, short values, `-V` bundle-only, the `-Zp`/`-pZ` report forms, the `EMERGE_DEFAULT_OPTS` prepend, the integer-width fallback and every error text; the contract suite stayed at 5219 passed with 0 failures. The recognition tables moved into the crate with the old `lookup` semantics, so a spelling the parser rejects still reports "recognized, but not yet implemented" where it did and "unrecognized arguments" where it did.

The same parser is the base of the agent's allowlist: a `ponte` peer's request is classified per job (`Update`, `Unmerge`, `Depclean`, `Sync`, `Select`, `Deselect`, `revdep-rebuild`, `qcheck`) and only that class's options and positional kinds pass, with `--ask`, `--color`, `--ignore-default-opts`, anything that moves the target, a bare or over-limit `--jobs`, `--backtrack` above 100 and an action smuggled in user text refused with their own reasons. The program is the absolute, lexically normalised `<EPREFIX>/usr/bin/<applet>`: the basename alone would let a peer run a script it owns as root, so that rule is a security boundary with its own tests. A real `portuale emerge -1` through the agent in a Debian/systemd container exited 0, gave 4 frames at 10 fps, a 0.2 ms middle-line view, the same `>>>` order as S0 and the expected refusals for `--root=/tmp` and `/tmp/evil/emerge`. The probe also found the musl build of `portuale` was broken on `libc::close_range`; the close-out fixes it with the same syscall on musl, and the Alpine build now produces static `portuale` and `portuale-agent`. Gates: workspace 4784 passed, contract 5219 passed, glibc+bash and the beds unchanged from #980, fmt clean, clippy 0 warnings. Residues #993-#1001.

## 02.979 #979 — the agent over TCP, with mutual TLS

`portuale-agent` can now serve ponte from another container without opening the Unix socket's trust model to the network. The connection handler is generic over any byte stream, and a second, opt-in listener completes a mutual-TLS 1.3 handshake before a single request byte is parsed: the client certificate must chain to the configured client CA (no name check, so that CA is dedicated), the server offers TLS 1.3 only with ALPN `portuale-agent/0`, the handshake has a 10 s timeout, at most 16 connections are served at once (a 17th accepted connection is closed, not queued), and the server key must be a root-owned 0600 file. The allowlist from #976 S2 is still the authorization: the TCP loop refuses to start unless the validator reports itself as `AllowlistValidator`. A plain-TCP peer is dropped after a one-byte peek, before rustls can answer.

The TCP socket is off by default: `portuale-agent-tcp.socket` ships with no `ListenStream=`, and a drop-in adds the address and the three TLS flags; the Unix socket keeps its `SO_PEERCRED` check and is otherwise unchanged. The shipped unit is a Debian/systemd shape (Alpine has no systemd package); the binaries under test are static Alpine/musl.

A two-container probe proved the path: container A ran systemd, both sockets and the agent; container B had only the `tls_client` example and a client certificate. Over mutual TLS, `emerge -1 =dev-libs/p980sig-1` exited 0 with 10 lines, 4 frames at 10 fps and `>>> Emerging (1 of 1) dev-libs/p980sig-1::testrepo` in the first frame; the same client without a certificate got `CertificateRequired` and created no job. Tests: the eight TLS cases (good client, no certificate, foreign CA, expired certificate, plain TCP, TLS 1.2, stalled handshake under paused time, the 17th connection), the fd-name/key-owner/validator-guard cases, 151 agent tests, and the full gate. Residues #1002-#1005.

## 02.982 #982 — pubgrub reports the work it actually does

`--solver=pubgrub` used to carry the #977 `progress` event with `nodes`/`deps` at 0, because the bridge counted nothing. It now counts: `BridgeRepo::versions_for` bumps `nodes` once per call and `deps` once per dependency atom handed to the engine, both through the `progress` handle in `ResolveRequest`, and `resolve_pubgrub_at` sets `index`, `resolve` and `order` like the backtracking path. `restarts`/`max_restarts` stay 0/0 while the engine runs — it has no backtrack budget — so a consumer reads `restarts <= max_restarts`, which the contract does. The price is measured, not assumed: user-space instructions pass the 1% gate by 30x (+0.034% without the variable, +0.017% with it; worst single run +0.164%), while an interleaved wall control found a repeatable ~0.9–1.8% on a 34 s `-puDN @world` resolve; the owner accepted that difference on 2026-12-05 (the resolution at the end of `LLM/evidence/02.982/STOP-wall.md`), the resolver being single-threaded and the event timer only reading the counters at 10 Hz. `test_982_pubgrub_progress` pins both counters above zero on the last line and keeps stdout/stderr byte-identical to the same pretend run without the pipe.

## 02.983 #983 — the rest of ponte's §5 rides on `PORTUALE_EVENT_FD`

With `PORTUALE_EVENT_FD` set, an `emerge` now writes the events ponte was still missing beside the #977 `progress` line. `plan` comes once per run after the merge list is final and before it is displayed, carrying the same entry objects `--json` prints, so a consumer can show what will happen before any work starts. `pkg_start` (`n`/`of`, `cpv`, `"kind":"source"|"binary"`) and `pkg_done` (`ok`, `duration_ms` measured from the matching start) bracket each package, `phase` names each phase that begins, and `fetch` reports a growing download at most once per file per 250 ms plus a final line, with `total` from the Manifest or Packages size (`null` only when neither exists). `prompt` is emitted before stdin is read, one `elog` per collected message carries its class lower-cased (`warn` for `WARN`), `news` carries the total unread, and sestante emits `file_changed` after an atomic write under `/etc/portage` (`euse`, `mirrorselect`). Lines longer than `PIPE_BUF` (a `plan` can be tens of KiB) are written in pieces under the sink mutex with one 1 s deadline for the whole line; a reader that stops reading kills the sink, never the run, and a run without the variable formats nothing and prints the same bytes. Four contract tests pin this end to end: a real `emerge -1 dev-libs/p983elog` keeps stdout/stderr byte-identical while its event stream has the plan first, one `pkg_start` with `n=1, of=1`, a phase, the two `pkg_postinst` messages as `elog` lines with their exact text, and `pkg_done` last; `--ask` with `n` on a pty gives one `prompt` and the unchanged decline; the fixture root with unread news gives one `news` whose count matches the printed block; and `--jobs 4` over two independent fixtures pairs every start with a done of the same cpv. Modes that do not emit: `--fetchonly` has no merge plan, `--json` returns before the `plan` site (residue #1008), and `dispatch-conf`/`etc-update` rewrites do not yet emit `file_changed` (residue #1007). Gates: workspace 4954 passed / 0 failed, contract 5224 passed / 0 failed (baseline `p979-gate` 4935/0 and 5219/0; the growth is the new unit and contract tests), fmt clean, clippy 0 warnings.

## 02.978 #978 — resolver progress in the `FEATURES=observability` snapshot

With `FEATURES=observability`, an `emerge` now publishes its resolver counters while it resolves, pretend included: the same `emerge-<pid>.json`/`.sock` the merge path writes gains one additive `resolve` object (`phase`, `nodes`, `deps`, `restarts`, `max_restarts`; `schema` stays `1`), updated by the #977 timer on every changed tick and once at the end of resolution, and removed before the merge monitor binds the same names. `portageq jobs` renders it as `  resolving: <phase>, <nodes> packages, <deps> dependencies, backtrack <r>/<m>`, and a snapshot from an older portuale or from a merge prints exactly as before. The files keep Portage's owner and modes (`0755` directory, `0644` status file, `0600` socket, no `chown`, the process's own uid/gid) — the earlier idea of a group-writable directory plus `chown` to `portage` was dropped because a phase-uid process could plant a symlink for a root write to follow — and a run whose user cannot write the directory publishes nothing and prints nothing, a chosen divergence from Portage's warning. The proof is the S0 probe of Portage 3.0.83 (`LLM/evidence/02.978/s0.md`, the oracle for owner, modes and pretend), the unit tests of the monitor, the timer, the modes and the jobs reader (including a stale socket and close-before-merge), the three contract cases (byte-identical pretend output with and without the feature, the unprivileged silence skipped when not root, and a live `resolving:` line on a 1207-package fixture world), and the final gate `p978-gate-final`: workspace 4967 passed / 0 failed, contract 5226 passed / 3 skipped / 0 failed against 4954/0 and 5224/0. No residue.

## 02.998 #998 — the agent's per-class allowlists are pinned, not widened

`Select`/`Deselect` admit exactly `--pretend`, `--verbose`, `--quiet`; `qcheck` admits exactly its 13 options in both spellings; `revdep-rebuild` needs `--pretend`/`--help` and refuses every other word. A later widening is a conscious edit that breaks a test. Runnable: `cargo test --release -p portuale-agent-proto allowlist_pins` (pins `select_list_is_exactly_pretend_verbose_quiet`, `qcheck_options_are_the_pinned_set`, `revdep_rebuild_without_pretend_is_refused`; the lists themselves are untouched, only crate visibility changed for the tests). Outcome recorded in commit `121a2be6` (lane `677920b1`); the batch tail ran the whole workspace green (5131 passed / 0 failed). Owner decision 2026-12-05 (a): no widening.

## 02.997 #997, #999, #1000, #1001 — agent hygiene: `EPREFIX`, typed sestante options, retention, allowlist file

The agent refuses to start on a relative `EPREFIX` (`checked_eprefix`, pin `relative_eprefix_refuses_to_start`); sestante jobs take typed options like `emerge`'s (`user_extra` threaded, pins `sestante_typed_option_is_accepted` / `sestante_typed_unknown_option_is_refused`, the 02.998 pins stay green); finished jobs are pruned by `Retention { keep_jobs: 200, keep_days: 30 }` (pins `prune_spares_live_jobs`, `finished_jobs_are_pruned_after_a_run`); and `/etc/portuale-agent/allowlist` (or `--allowlist PATH`) can only remove rows or narrow a row's options (pin `unknown_rule_refuses_to_start`, `validate_argv_reports_the_accepted_options`; `Validated` gains the additive `options` field, which needs no ponte follow-up — `grep -rn Validated ../ponte/src` is empty). Runnable: `cargo test --release -p portuale-agent -p portuale-agent-proto` (scoped suites green per task commits `52cc1f76`, `fbb5b319`, `0f1acc0c`, `2a21a145`; lanes `d55bf16d`, `0268e918`, `3543f4b9`, `344350d1`). Owner decisions 2026-12-05: retention 1(a), closed list 2(a), non-existent absolute `EPREFIX` ignored (3), option narrowing via `Validated.options` (4), typed sestante options (5).

## 02.1002 #1002, #1003, #1004 — agent TLS residues: documented, and the quota declined

Documentation only, no code change. Both sockets are always enabled together (unit comment, network doc and `server.md` note; `cargo test --release -p portuale-agent --test units` stays green, commit `68b0725d`); client certificates are short-lived by design (30-day `openssl` recipe, cron/systemd-timer renewal, CA rotation as the emergency path; no CRL/OCSP check, commit `a74c2d7d`); the per-certificate quota is decided not-implemented (Task 2 dropped, no code). Runnable: `python3 LLM/tools/check_links.py LLM docs` (0 broken links) plus the units test above. Owner decisions 2026-12-05; #1004 closed as decided, not implemented.

## 02.990 #990 — a failed `pkg_postinst` records nothing in world, and Portage 3.0.83 agrees

The plan's premise correction stands: `_MergeProcess._proc_join_done` never runs, so `EbuildMerge._merge_exit` returns before `Scheduler._world_atom` — no world record, no `Recording` line, and a following `emerge --depclean -p` offers the installed package, on source and binary roots alike. Owner decision 2026-12-05 (b): parity, no behaviour change. Runnable: `pytest -k failed_postinst` in pmtest (pins `test_emerge_failed_postinst_keeps_the_world_empty` — the renamed `..._matches_portage` — plus `..._oneshot_records_nothing` and `..._then_depclean`; portuale commits `2943cea5`, `24fde083`, pmtest `a2e29e9`, capture `LLM/evidence/02.990/s0.md`). No product code changed, so the batch tail only confirms nothing moved.

## 02.991 #991 — `gemato_piped` tolerates a child that exits before reading

`gemato hash` without `-H` exits 2 without touching stdin; the 8 MiB payload makes `write_all` meet the closed pipe deterministically, so the red is not load-dependent. A `BrokenPipe` is now the child's answer (exit code and stderr asserted), every other write error still panics. Runnable: `cargo test --release -p sestante --test gemato` (pin `piped_child_that_exits_early_is_not_a_panic`; commit `05d01337`, test-only, lane `4856ca54`). The batch tail re-ran the workspace and `-p sestante` suites green.

## 02.987 #987 — the `--keep-going` resume checks the installed copy's full atom

For every `DepEdge` on the failed package the resume asks `best_installed_match` with the edge's evaluated atom (so a conditional USE dep is the dependent's) and the unevaluated atom as the IUSE gate: version, slot, sub-slot, USE deps and repo must all match, else the dependent is dropped with the existing notice. Decided widening (owner 2026-12-05): an installed copy in another slot may meet an atom without one. Runnable: `cargo test --release -p portuale met_by_installed keep_going` (cases `sub_slot_mismatch_is_not_met`, `other_slot_does_not_meet_slotted_atom`, `plain_version_atom_still_met`, …) and in pmtest `pytest -k keep_going_resume_checks_the_installed_copy_fully`; Portage 3.0.83 capture in `LLM/evidence/02.987/s0.md` (with the `STOP-fixture-install.md` firing and fix). Commits `5e86d430`, `a9829b1e`, `6c7ad991`, `1155f0df` (lanes `46b3cd78`, `6ce5c50b`, `2e45972a`, `1eac2ee2`; pmtest `763d406`, `ffa8b26`); merge gate `LLM/evidence/merge-gate-backlog-batch-1205.md` and L0 `l0-20261205T230638Z` shared with the batch tail.

## 02.989 #989 — one explicit deterministic mode; the default prints the value

`PORTUALE_DETERMINISTIC=1` is the only thing that replaces a varying value (`0.00` seconds per owner decision 2026-12-05 (b), `PLACEHOLDER_STAMP`, `max_skew + 1`, `PLACEHOLDER_SOCKET_PATH`); without it the same format prints the measured value, terminal or not. The Task 1 inventory found three further `mode` sites (build-log stamp, IPC clock-skew line, socket path) plus the mrg parity test; the resume banner is measured from the failure mark (D1) and the beds do not set the switch (D2). Runnable: `pytest pytests-contract-suite/test_deterministic_mode.py` (pins `test_modes_differ_only_in_the_value`, `test_default_mode_prints_a_value`) and `cargo test --release -p portuale timing deterministic` (pins `timing_line_never_prints_the_cut_form`, `resume_banner_has_a_value`, …). Commits `42f93331`, `c108385c`, `50cc0421`, `bb55bac8`, `f7b851d8`, `1ddc4ee4` (pmtest `4a22e74`, corpus bless `1ab9c3b` — #989 blessed last); shared merge gate and L0 as above.

## 01.1010 #1010 — a symlinked package directory keeps its repository category

Portage 3.0.83 keeps `cat-a` for both `emerge` and `ebuild <symlink>` on a scratch `overlay/cat-a/pkg -> main/cat-b/pkg` (oracle `LLM/evidence/01.1010/s0.md`); portuale used `cat-b` because `compute_environment` canonicalised the path. Identity now comes from the lexical repository path, so phase `CATEGORY`, `PORTAGE_BUILDDIR`/`WORKDIR`, the aux-metadata repo and the VDB key all keep the overlay category, while reads follow the link; a link leaving the configured repository set is refused with one warning. Runnable: `cargo test --release -p portuale keeps_the_overlay_category` (pins `compute_environment_keeps_the_overlay_category_for_a_symlinked_package_dir`, `run_source_merge_installs_a_symlinked_package_under_the_overlay_category`, `package_dir_symlink_outside_the_repos_is_refused`; commit `20dd1cb5`, lane `726ea2c9`); shared merge gate and L0 as above. Residue filed as #1011 (the crossdev overlay ships no md5-cache, so every cross build takes the depend-phase provider).

## 09.968 #968–#975 — gemato takes a fractional `--timeout`, emirrordist converges on the original

`gemato --timeout 2.5` is now accepted by every command that takes the option (`refresh.rs::timeout_arg`: digits with at most one inner dot, value above zero); anything else (`inf`, `nan`, `0`, negatives, `1e1`, `.5`, `2_5`, padding) is refused up front with `argument --timeout: invalid value` instead of reaching `curl` or dying in a Python traceback — a decided difference from `float()`. The value reaches `curl --max-time` unrounded (`2.5`, `180` by default) and `ceil` into the isolated home's `dirmngr.conf` (`resolver-timeout`/`connect-timeout`). `emirrordist` without `--mirror` is a usage error (exit 2, `No action specified`); a stray word is refused where the original ignores it. Attempts follow Portage's `_next_uri` (mirrors first while more than half the budget is left, primaries always, even past the budget; `--tries 0` stays unlimited, Q37); `RESTRICT` conditionals are dropped without consulting USE (`restrict_unconditional`); and `--strict-manifests` is pinned per case against Portage 3.0.83 (unknown digest kept as `incomplete digests`, malformed line dropped as `digest entry missing`, duplicate name last-wins — the port's refusals under `y` stay decided, as do the scan-time `--distfiles-db` fill and the bare log names without it). The check phase streams through `verify_digests_reader` (64 KiB) instead of reading whole files: the 512 MiB sparse-file pin drops from 531312 KiB to 7328 KiB peak RSS, and 200 16 MiB files check in 1.54 s at `-j1` and 0.20 s at `-j8`. Runnable: `cargo test --release -p sestante --test emirrordist check_streams_a_large_file` (green in `/var/tmp/opencode/sestante968b.log`, where the whole `-p sestante` run is 918 passed / 0 failed) and `cargo test --release -p sestante --test gemato timeout`; captures `LLM/evidence/09.968/t1-timeout.txt` through `t5-tries.txt`. Commits `3fb9c445`, `2a738e6b`, `6307bdcb`, `b7353464`, `3e05a86e`, `acee49ab`, `2625121b` on `backlog/batch-1205` (lanes `e8905dec`, `157b8e14`, `09b0e14d`, `0744676b`, `3629c640`, `8062287d`, `284c2db2`); the batch tail ran the workspace green (5132 passed / 0 failed) and the contract suite with **5230 passed / 0 failed** plus the pre-existing corpus-drift review flags (`/var/tmp/opencode/gate-batch-4.log`); the `#983` test that failed the earlier run was a stale pin and passes with pmtest `9aa1381`. Residue filed as #1013 (the reader passes a distfile whose only Manifest digest is an unknown algorithm).

## 02.1005 #1005, #1006 — `portuale-agent` rides the musl gate; Alpine 3.25.0 and the 1.98.1 floor

`musl/Containerfile` builds `--package portuale-agent` and copies `/bin/portuale-agent` into the `FROM scratch` image, so a dependency that breaks the agent on musl fails the gate: a scratch worktree with `compile_error!("musl red probe")` behind `#[cfg(target_env = "musl")]` fails the build with `error: musl red probe` from `portuale-agent` (log `/var/tmp/opencode/musl-red.log`). The green run passes all 25 smoke checks on `alpine:3.25.0` — including `portuale-agent --help` (rc 0, usage from inside scratch) and the no-socket run (rc 2, `no listening socket`) — image `portuale-musl-smoke:green-batch-1005b` (log `/var/tmp/opencode/musl-green2.log`). The floor is 1.98.1 (`rust-version`, `AGENTS.md`, `docs/CONTRIBUTING.md`; #1006 text now says Rust 1.100.x, apk `1.100.1-r0`): `RUSTC=/usr/bin/rustc-bin-1.98.1 /usr/bin/cargo-bin-1.98.1 check --workspace --all-targets` finishes without errors (log `/var/tmp/opencode/floor1005.log`). Runnable: `MUSL_SMOKE_TAG=portuale-musl-smoke:green-batch-1005b bash musl/smoke_test.sh` (needs a container engine, ~5–15 min; the log above is the live green run). ponte's `rust-version` stays `1.95` and no `tls_client` example is built, both by owner decision. Commits `fbbf86dc` (lane `2ced981f`), `05894ddf` (lane `44fedd18` — the plan text's `44fedb18` is a transposition), needle fix `d842475b`, base `a78e61fe`; the same batch tail gate as above (workspace 5132 passed / 0 failed, contract 5230 passed / 0 failed; `/var/tmp/opencode/gate-batch-4.log`).

## 02.993 #993, #994, #996 — forced kill, terminal input, and job-state events

`kill` sends SIGKILL to the whole job (its systemd scope, or every process group of its session) and records `cancelled` with `last_event "killed"`; while a package merges it is refused `{"error":"refused","reason":"job is merging a package; use cancel"}` and `cancel` still works. `input` types base64 bytes (4096 cap), `answer` one line plus newline, `resize` a 1–200 by 1–500 size with replay at the recorded sizes; `subscribe_events` (optional server-side `job` filter, 64-slot queue, one `lagged` then close, resync with `list`) pushes state frames only (residue #1014). Runnable: `cargo test --release -p portuale-agent -- kill input resize subscribe` and `cargo test --release -p portuale-agent-proto --test roundtrip -- kill event` (the named pins are green in the batch tail gate below). The systemd probe (`LLM/evidence/02.993/probe.md`, raw in `probe-raw/`, on `main` `c6504aca`): `kill` during `pkg_preinst` of fixture `dev-libs/p980kill` answered the refusal with the scope active, then the job finished `done`/exit 0 with the VDB entry and payload; a shell job's `kill` was accepted and ended `cancelled` with `last_event killed`. The first attempt's postinst failed for want of `bzip2` in the minimal image; the evidence records it and the clean rerun above is the proof. Commits `1497cb59` (lane `563c957a`), S0 `5f4938d9` (lane `69acc94f`, whose message has no #993), `fc94eb39` (lane `f583c39f`), `af1baba0` (lane `fb7dbfd2`), `977c3ce9` (lane `74236983`) on `backlog/batch-1205` (merged into `main` as `c6504aca`); the code was covered by the batch tail gate (`/var/tmp/opencode/gate-batch-4.log`: workspace 5132 passed / 0 failed, contract 5230 passed / 0 failed); this probe adds evidence only, no separate gate. Residues #1014 (states-only stream) and #1015 (adopted `none`-scope kill).

## 02.995 #995 — attach and the opt-in root shell

`attach` binds one connection to the running job's PTY (rows/columns/screen first, then base64 `AttachData`, `AttachInput` to type, `detach` to release; a second writer gets `busy`, a slow reader is dropped, a finished job ends at once), and `--allow-root-shell` admits the single fixed argv `["<EPREFIX>/bin/bash", "-l"]` as a normal queued job on both transports, logging `portuale-agent: root shell started by <peer>` (Unix uid, TLS certificate fingerprint). Runnable: `cargo test --release -p portuale-agent -- attach reattach root_shell` and the `attach_client` example (`crates/portuale-agent/examples/attach_client.rs`, commit `915a3858`). The two-container probe (`LLM/evidence/02.995/probe.md`, raw in `probe-raw/`, on `main` `c6504aca`): over the Unix socket and over mTLS from `pa-b` to `10.89.79.10:7443`, typing `id` printed `uid=0(root) gid=0(root) groups=0(root)`, a reattach typed `unix-reattach-ok`, and `exit` logged out; the audit lines are `root shell started by 0` and `root shell started by 3843846e53e3ef126f71c0fe4c5e3a8fd834d737026b7a2f5fddab9cefcf4135`. The planned `dispatch-conf` step is cut to residue #1016: the allowlist admits only `emerge`/`revdep-rebuild`/`qcheck`, so the request was refused `InvalidArg { index: 0, token: "/usr/bin/portuale", reason: "program not allowed" }`. Commits `f2818d7a` (lane `7eeceade`), `29209b1d` (lane `b6d9a5f0`), `1b6040f9`, `404ca11f` (lane `2f0a56bc`), `f5fa77c6` (lane `20242e04`), `915a3858` on `backlog/batch-1205` (merged into `main` as `c6504aca`); the code was covered by the batch tail gate (`/var/tmp/opencode/gate-batch-4.log`: workspace 5132 passed / 0 failed, contract 5230 passed / 0 failed); this probe adds evidence only, no separate gate.

## 03.1007-1016 — the residue batch (#1007, #1008, #1009, #1011, #1013, #1014, #1015, #1016)

Branch `backlog/1007-1016-residues`, plan `LLM/03.1007-1016-residues.opus.md` (its "Execution record" lists the deviations). **#1007:** `cfgprotect::install_keep` reports `file_changed` after its rename, so `dispatch-conf` (all replace paths) and `etc-update` share one site; `cargo test --release -p sestante --test file_changed_event` (`dispatch_conf_reports_the_replaced_target`, `etc_update_reports_the_replaced_target`: one event per replaced file, none on a discard-only run); portuale `3c9b0c27`. **#1008:** a `--json` run writes the `plan` event equal to the printed `entries`, `--fetchonly --json` writes none; pmtest `test_983_events.py::test_1008_json_run_emits_the_plan_event` (pmtest `157adf0`), portuale `7364593b`. **#1013:** a Manifest line with only unknown digests is `IncompleteDigests`, once before any download in `portuale`'s fetch; `cargo test --release -p portage-fetch -p portage-binpkg` and `-p portuale fetch_src_uri_refuses_a_manifest_with_only_unknown_algorithms_once`; `9e752749`. **#1014:** `JobEvent::Raw` carries the job's event lines to subscribers, published before the merge watch; `cargo test --release -p portuale-agent --test runner -- subscriber_sees_the_jobs_event_lines a_raw_flood_cuts_a_slow_subscriber`; `ccc157b2`. **#1015:** an adopted `none`-scope job is killable, a recycled pid is not; `cargo test --release -p portuale-agent --test runner -- kill_with_unknown_merge_state_follows_the_rule an_adopted_kill_refuses_a_foreign_pid`; `6210083f`. **#1016:** `dispatch-conf` and `etc-update` are closed allowlist rows (`cargo test --release -p portuale-agent-proto`, `-p portuale-agent --lib auth`), and their jobs run with `EDITOR`/`VISUAL=/bin/false` (`a_config_update_job_cannot_open_an_editor`) because the menu's edit key would otherwise be a root shell; `23798235`. **#1009:** the five `imlate` slices, `cargo test --release -p sestante --test imlate` 25 passed, 0 ignored; `f4f6aa06`, `44cc0522`, `9810eb70`, `62a34d28`, `eb0f37b7`. **#1011:** measured, not changed: cold binutils 3.09 s against 0.43 s warm and 0.44 s seeded (`LLM/evidence/09.1011/mdcache-cost.md`), residue #1018; `1d3965d6`. Not proven: a real interactive `attach` run of the applets (#1019).


## 03.1019 #1019 — `dispatch-conf` as a real agent job over `attach`

Built from `git archive` of `1fa97491` plus the new `attach_client --events` action, static musl binaries in `alpine:3.25.0`, and run in the two-container recipe of 02.995 (evidence `LLM/evidence/02.995/probe-1019.md`, raw captures in `probe-1019-raw/`). Without `--allow-root-shell` both `sestante dispatch-conf` and `sestante etc-update` are refused at argv index 0 with `needs --allow-root-shell: its editor key is a root shell`. With the flag, `run` of `dispatch-conf` is accepted, `attach` shows the diff of a planted `._cfg0000_probe1019.conf` (`a=1 b=1` to `a=2 b=1`) and the prompt, `u` replaces the file, removes the update, archives the old bytes and the job ends `done`/exit 0; `q` keeps the update pending; `e` prints `sh: 1: nano: not found` and returns to the prompt, leaving no editor running. A second connection with `attach_client --events` receives `{"event":"raw",...,"line":"{\"ev\":\"file_changed\",\"path\":\"/etc/probe1019.conf\"}"}` between the `running` and `done` state events. Over mTLS from another container the same run gives the same result and the audit line carries the client certificate fingerprint; Unix starts write `root shell started by 0`, one line per accepted start (seven in all, `etc-update -p` included). `etc-update -p` is a plain job (no `attach`), `done`/exit 0, files untouched; `etc-update --automode -9` is refused by the agent's validator (`index 3, token "-9", not allowed for this job`), so the applet's own refusal is not reachable through the agent. This is one probe, not a repeatable test; the in-process socket test with a real applet is not filed.

## 09.1017 #1017 — links in `dispatch-conf` and `etc-update`

A protected tree full of links (`/etc/ssl/certs/*.pem`) is now listed, shown, accepted, archived and logged as links, and no code path reads or writes through a link. Before: both tools skipped every pair with a link on either side (`update is not a regular file`, `target is a symbolic link`; `LLM/evidence/09.1017/raw/d.err`, `e.err`). Red then green: `cargo test --release -p sestante --test cfgprotect_links` (`dispatch_auto_replaces_a_link_only_when_the_rules_say_so`, `dispatch_auto_unmodified_rule_compares_the_archived_link`, `dispatch_answers_u_replaces_link_file_and_missing_kinds`, `dispatch_m_refuses_two_links_and_a_link_file_pair`, `dispatch_prompt_shows_a_symlink_line`, `etc_update_modes_handle_links`, `a_link_that_leaves_the_root_is_refused`) and the changed pin `symlinks_are_not_followed` in `tests/etc_update.rs`; every test snapshots a second scratch directory that holds the link destinations and finds it unchanged, and the `file_changed` event names the link path. Compared with host Portage 3.0.83 on the same five pairs (`LLM/evidence/09.1017/s0.md`): replace, archive and `.dist` shapes are equal for link over link, missing over link and link over file. A regular update over a target link differs on purpose (D3): `etc-update` there writes through the link into its destination and `dispatch-conf` silently drops the update (it diffs the update against itself), while sestante replaces the link and leaves the destination alone. Owner decisions as decided: D1 link over link is shown as `SYM:` lines and `m` is refused; D2 a kind change is shown as a `type:` line and never followed; D3 as above; D4 a link with no target is installed; D5 a relative update link climbing above `--root` is refused with `link leaves the root`, absolute texts are read in the root's namespace; D6 equal text drops the update and a link change is applied only on a masked target or when the archived `.dist` link equals the current one. A scratch copy of the real `/etc/ssl/certs` (236 links) gave the same results with `--list`, `--auto`, `--answers=uuuu` and `etc-update -5`. Not proven: a run on the host `/etc`, and the Portage-only `.dist.new` step and `.1`..`.9` archive rotation (already a documented difference).

## 02.1022-1028 #1023 — remote ledger keeps 50 lines per side

Both sides of the remote position ledger now keep the newest fifty lines: the server side rotates in `ledger_append` (`crates/portuale/src/remote/ledger.rs`, one `LEDGER_KEEP: usize = 50` constant) and the client side in the merge script (`crates/portuale/src/remote/merge_flow.sh:212`, `tail -n 50`). `--remote-require-ledger-match` still compares only the newest line, so the wider window changes no gate. Red then green: `cargo test --release -p portuale --lib ledger_append` (`ledger_append_keeps_the_last_fifty_lines`: 60 appends, 50 kept, `line10`..`line59`; `ledger_append_trims_an_existing_ten_line_file_only_when_over_fifty`: 10+1 stays 11 in order) and `... rotates_the_client_ledger` (`merge_flow_rotates_the_client_ledger_to_fifty_lines`: embedded `MERGE_FLOW` carries `tail -n 50`, not `tail -n 10 "$LEDGER_FILE"`); mutation check reverts only the two production files and all three fail, restored all three pass. `docs/remote-merge.md` §8 says 50; the "last-10" lines in the plan-history section stay as the slice-5 record (code wins). Commit `6cec8b8a` on `backlog/1022-1028-ponte`; workspace gate 1567 passed with only the two baseline xattr-order failures.

## 02.1022-1028 #1028 — two `mrg` runs share one server through a lock

S0 started two local-transport `mrg` runs at once (two `--remote-hostname`
values, one shared `PKGDIR`, one binary) and observed a genuine race, 18/20:
the loser reported `downloaded size 18446744073709551615 != index SIZE 5131`
because the winner renamed `<file>.partial` to the final between the loser's
copy and its metadata check (`LLM/evidence/02.1022-1028/1028/red.txt`). The
unique-temp fix was STOPped (five existing tests pin the `<file>.partial`
contract: `FETCHCOMMAND FILE=`, resume pre-seed, `MissingDigests`, leftovers),
so both download paths now hold a destination `PortageLockfile`
(`.{basename}.portage_lockfile`, blocking exclusive `flock`, unlinked on
release) across fetch+verify+rename, reusing a verified final instead of
downloading twice; a read-only destination falls back to lock-free reuse on
`EACCES` only. Red then green: `cargo test --release -p portuale --lib
two_hosts` (S0 pin 20/20 post-fix; reuse test deterministic red/green) plus the
`create_dir_all`-message and read-only-reuse tests in `emerge_getbinpkg`;
mutation reverts the production file and the reuse test fails deterministically
while the S0 pin fails 1/20 with the same race signature. Ponte can now share
one server user, `PKGDIR` and binhost cache between concurrent runs for
different hostnames (`docs/portuale-agent-network.md`: run several agents, one
per group of hosts). Left open: the in-place binhost `Packages` cache write can
still tear under two concurrent writers (filed as #1029). Commit `67c0c3fa` on
`backlog/1022-1028-ponte`; workspace gates 1569 then 1571 passed with only the
two baseline xattr-order failures.

## 02.1022-1028 #1024 — preflight per check, `--json`, exit 0/1/255

The preflight-only run now prints one `mrg:   <name>: ok|fail <detail>` line per gate (six structured checks) before the unchanged `>>> Remote preflight H: ok` summary, prints the same report as one JSON object with `--json` (`{"host","ok","checks":[{"name","ok","detail"}],"unreachable"}`, stable key order, nothing else on stdout), and exits 0 on pass, 1 on a failed gate, 255 on an unreachable client (typed `PreflightError`, never message matching). The real-run paths keep exit 1 for unreachable. Red then green: `cargo test --release -p portuale --lib preflight` (13 passed: per-check lines, fail+1, bare-`--json` object with key order and `"`/`\` escaping, 255+JSON over a closed loopback port, and the real-run-keeps-1 guard); the pmtest half updates `test_mrg_remote_unreachable_client_is_exit_1` to exit 255 (owner-authorized, entry-mandated). Warn-only gates print a per-gate `fail` line without failing the run, and binary-gate failures report only through the summary (both documented in `docs/remote-merge.md`). Commits portuale `1a0e6f17` + pmtest `69ac735` on `backlog/1022-1028-ponte`; workspace gate 1577 passed with only the two baseline xattr-order failures.

## 02.1022-1028 #1022 — the agent admits a deny-by-default `mrg` job class

The agent allowlist refused `mrg`, so ponte could not start a remote install.
It now admits a `JobClass::Mrg` class: `mrg` and `portuale mrg` program words
from the trusted bin directory, a dedicated option table of exactly the 21
`remote_*` longs plus required `--getbinpkgonly` (deny-by-default; the
`emerge` table and its parser are untouched, and the two phantom doc rows are
not admitted). Values are checked by kind (host name without leading dash,
port 1-65535, absolute paths, `server:`/`client:` placements, closed choices);
`--remote-ssh-args` stays one free-text value. A user-typed action or
target/behaviour word is refused as changing the command; remote options
without a hostname are refused. Red then green: 12 phase-T tests
(`program not allowed` without the class) plus fix-round refusal tests,
an auth-crate program test, and a real-agent local-transport run ending
exit 0; mutation reverts the validator/auth arms and all fail. The new
`docs/portuale-agent-network.md` section "Threat model of the `mrg` class"
names the three admitted capabilities in plain words (arbitrary ssh command
execution, use of any readable key file, shipment of any readable file) and
says isolating the agent is the installer's job. Commit portuale `eb1d6970` on
`backlog/1022-1028-ponte`; workspace gates green with only the two baseline
xattr-order failures.

## 02.1022-1028 #1025 — `--remote-list-installed` lists the client read-only

`mrg --remote-hostname=H --remote-list-installed` prints one JSON array, sorted by `category/package-version`, of `{"cpv","slot","repository","build_time"}` for every installed package (missing repository → `null`, missing slot → `"0"`, bad build time → `null`), over the existing multiplexed connection — one `pull_dir` for a client tree, zero ssh calls for `--remote-vdb=server:<path>` — without installing the client binary and without writing to the client, the ledger, or `PKGDIR`. Refused with atoms, `--remote-binpkg` or actions (exit 2, combination named). Red then green: 11 local-transport tests plus 5 agent tests (class exception: no `--getbinpkgonly` needed, hostname required, listing in `MRG_CHANGES_COMMAND`, 23-long pin); Gate G caught two real failures on the way (a production `.keep()` rejected by `temp_dir_keep_scan`, an `open_vdb_dir` call shape rejected by `no_hand_built_vdb_paths`), both fixed by using the blessed shapes. Mutation reverts the option/reader/branch/class row and the listing tests fail (agent) or do not compile (binary — coupling); shared kind checks pass either way. Commit portuale `9fb0e84c` on `backlog/1022-1028-ponte`; workspace gate 1589 passed with only the two baseline xattr-order failures.

## 02.1022-1028 #1027 — remote runs emit NDJSON events on `PORTUALE_EVENT_FD`

A remote run now reports `remote_preflight` (one per check, `name`/`ok`/`detail`), `remote_unit` (`cpv`, `stage`, `merged`/`failed`/`skipped:<reason>`), `remote_summary` (merged/failed/skipped counts) and `remote_error` (closed reason: `unreachable`, `clock_skew`, `ledger_mismatch`, `no_writable_binary_dir`, `arch_mismatch`, `host_key_changed`, `other`) through the existing `EventSink`, beside unchanged text. `host_key_changed` is detected by parsing ssh stderr with a plain `contains` on the two host-key sentences (the bytes were already captured at every failure point — no new capture path); unknown failures emit `other`. Text output is byte-identical with and without the fd, and a missing fd stays a no-op. Red then green: 12 event tests (11 outcomes + warn-path silence), plus a forged-SIZE keep-going run that observed real `failed`+`other`. A warn-path emission found by review was moved to fail-hard sites. `skipped:` never triggered (`required_by` empty in the binary plan — filed as #1030). Commit portuale `5445f099` on `backlog/1022-1028-ponte`; workspace gates 1600→1601 passed with only the two baseline xattr-order failures.

## #1035: a failed build heals a stale pinned dependency (2026-12-11)

Run `/Portuale/2026-12-11T02:00:04-00:00` planned 86 packages correctly on both
sides, then `openmp` and `lldb` failed at configure: the installed `clang`
satisfied every dependency but had been compiled against LLVM 23.1.6. The
dependency graph cannot show that, so the fix is failure-driven: after a failed
build phase, `stale_pinned_closure` walks the entry's `=`/`~`/`:=` pins and
returns the installed packages whose newest file predates a pinned dependency's
`BUILD_TIME`; they are rebuilt from source, dependencies first, and the build is
retried once. What this proves: the heal fires on the stale shape and not on a
healthy one (two scheduler tests, red with the heal off), and glibc+bash still
merge on both VDB backends. What it does not prove: that the real `clang`/`lldb`
case heals (no real-tree run yet), why clang was stale in the first place, or
that the foreground serial path is covered (#1036). Plan-time detection is #1037.

The first real-tree run of the stale-pin heal (`/Portuale/2026-12-11T20:47:05-00:00`, same `openmp`/`lldb` failure, rc 1) proves only that the first rule was wrong: it used the newest file of `clang` (its libraries, written after `llvm` was installed) and followed only pins from the failed package (`openmp` needs `llvm-core/clang` plain). The detector now looks for a file made in the 6 h before the pinned dependency's install and checks the failed package's plain dependencies; eight unit tests pin both shapes. Not yet proven on the real tree: that the next run heals `clang` and merges `openmp` and `lldb`.

The second real-tree run of the stale-pin heal (`/Portuale/2026-12-11T22:41:05-00:00`, same start state as the failing runs, `--skip-portage`) proves the heal on the field case: `openmp` failed at configure, the notice named `llvm-core/clang-23.1.7-r1` as the only stale package, `clang` was rebuilt and merged, `openmp` then built and merged on the retry, `lldb` merged with no second heal, and the merge ended rc 0 with 102 of 102 jobs complete. What it does not prove: that Portage reaches the same end state from here (it was skipped), why `clang` was stale in the first place, or that the foreground serial path is covered (#1036). The run's `fs-check` did not execute (its script path does not exist on the host), and its `[breaks-system]` remark is the heal notice itself.

## #1012: crossdev writes the per-package env and the toolchain builds from an empty root (2026-12-13)

`sestante crossdev -t riscv64-unknown-linux-gnu --init-overlay --execute --root <scratch>` now writes the original's
`package.env` and `env/cross-<tuple>/*.conf` files before the first emerge, and a run from an empty root (as root, because
the toolchain eclass chowns to 0) builds binutils, headers, glibc and gcc to rc 0. What this proves: glibc configures with
`--host=riscv64-unknown-linux-gnu` and headers inside the root, `--check` reports every line ok, and a hello-world compiles to
a RISC-V ELF (`LLM/evidence/01.1012/t9-clean.md`, oracle `s0.md`). What it does not prove: a run as a normal user (the chown
needs root), other tuples than riscv64, or the rest of #880's checklist.

#1041 — the red `r` marks a package filed in a forced-rebuild set, upgrade or not (2026-12-13, reverses #819 and #810). Portage's lowercase `r` is `force_reinstall` (`output_helpers.py:608`), set when a `_gen_reinstall_sets` argument matches the row (`resolver/output.py:813-817`); a same-version reinstall is the capital `R` in the next column, so `r  U` says "filed by the auto-rebuild or replace set, and moving to a new version". The earlier rule "`r` marks a reinstall, never an upgrade" hid it. `pretend::run` now tags every member of the slot-operator replace set again, and `mbabilib`, `p569`, `p589b`, `p589d`, `w602` read `r  U`; the bed allowlist entry `slotop-provider-r-on-upgrade` is gone. Pins: `python3 -m pytest pytests-contract-suite/test_emerge_pretend_contract.py -k "built_parent_update or test_598 or test_601 or test_602 or test_608" -q`. Gate 2026-12-13: cargo 5254 passed, contract suite 5241 passed, fmt and clippy clean. What it does not prove: that `dev-lang/go` is filed in the replace set on the real tree (#1042), nor the bed L0 run.

## #880: sestante crossdev builds, cleans and checks a cross toolchain (2026-12-13)

`sestante crossdev -t riscv64-unknown-linux-gnu --init-overlay --execute --root <scratch>` builds the six steps (binutils,
linux-headers, libc-headers, gcc-stage1, libc, gcc-stage2) by calling `portuale emerge --oneshot` as a child, in one run from
an empty root with rc 0 (as root, because the toolchain eclass chowns to 0). `--check` then reports every line `ok`,
`riscv64-unknown-linux-gnu-gcc -dumpmachine` prints the tuple, and a hello-world compiles to a RISC-V ELF
(`LLM/evidence/09.880/t9-run.md`, log `t9-rerun.log.gz`). `--clean TUPLE --yes`, `--spec PATH` and the refusal of a live `/`
without `--i-know-this-writes-the-live-system` are pinned by tests in `crates/sestante/tests`. The write-site review found two
sites without a root-confinement check (`link_tools_into_target_bin`, `relink_absolute_tools`) and `c73bbe2b` fixes them with
a red test. What it does not prove: a run as a normal user, other tuples than riscv64, or a live-root build.

## #1021: `mrg --pretend --remote-*` previews what the client would receive (2026-12-13)

With `--remote-hostname`, `--pretend` takes the front half of a real remote run: usage checks, ssh preflight and the pull of the client's `/etc/portage`. It prints `Remote: <host>`, the plan rows resolved with the client's config, then the binary-plan check (exit 2), the vdb shadow and the ledger match (exit 1), and `would ship N unit(s)`. It does not install the client binary, write a ledger or ship a unit. Five pmtest pins in `test_portuale.py` (`-k test_mrg_pretend_remote`) run the preview and the real run on the same scenario and compare the exit code and message; one more checks that the client bin dir, the client vdb and the server ledger stay untouched while a control real run changes them. Rust tests in `remote/tests/client_binary.rs` cover the same plus the non-binary entry. What it does not prove: a failing vdb shadow or an unreachable client over real ssh (#1043), and the previews of per-unit phases (out of scope).


## #1044 and #1048: stage1 of the real-seed cell plans and starts merging (2026-12-14)

`emerge` of the stage1 package list with `ROOT=/tmp/stage1root` no longer reports a circular dependency that the seed's Portage does not report: build-time edges (DEPEND, BDEPEND, IDEPEND) that the running root satisfies are not edges of the cross-root cycle check (`cycles.rs`; Rust test `cross_root_build_time_edges_satisfied_by_the_running_root_close_no_cycle`, L0 bed green, `LLM/evidence/09.1044/`). The pretend pass serializes entries that share a build directory (test `pretend_pass_serializes_entries_sharing_a_builddir`, red before, green after; chroot run with perl pinned twice no longer shows the shared-directory errors, `LLM/evidence/09.1048/findings.md`). What it does not prove: that the cell's perl failure had exactly this cause (its plan was not captured), or that stage1 completes: the cell then stops on the same race in the build pass (#1049).

## #1049 to #1053: the real-seed cell reaches the build of `pax-utils` and stops on a bootstrap cycle (2026-12-14)

The scheduler no longer builds one package twice in one build directory (#1049), and every row of a package now waits on the packages that require it (#1051). Both are pinned by unit tests and the merge gate (glibc and bash merge 2 of 2, 0 unexplained). This does not prove the cell passes: it does not. Stage1 stops at `app-misc/pax-utils` because the helper `meson-format-array` sits in a ring of waits (#1053), so the stage1, stage2 and stage3 tarballs were never produced and #864 S6c-3 is open.

## #864 S6c-3: the real-seed catalyst cell builds stage1, stage2 and stage3 (2026-12-16)

Run in a QEMU guest with a real stage3 openrc seed, catalyst's own specs and portuale as the builder inside the chroot. Stage1 and stage2 pass in run l6cat39. Stage3 (296 packages, `emerge -e @system` at `ROOT=/`) passes in run l6cat52, and the grade-only run l6grade1 passes the tree checks: the tarball unpacks, it has `/bin/bash`, a VDB and no builder in `/usr/local/bin`, its own `/usr/bin/emerge` starts in a chroot with `/dev` and `/proc`, and ours starts against its glibc. Stage3 needed three scheduler wait fixes for stage builds (waits on later reinstalls, `BDEPEND` waits with one root, the post dependency of `pam`) and an exit-code fix in the driver; each has a unit test. The proof is split: stages 1 and 2 and stage 3 come from different runs, stage 3 with the earlier tarballs copied in, so no one of those runs carries every fix through all three stages.

The split is closed. Run l6full1 (2026-12-16, about 3.5 hours) went through stage1, stage2 and stage3 in one go with every fix and no preseeded tarballs: all nine steps exit 0, the three tarballs unpack, and the tree checks pass (0 FAIL, `differential-test-bed/logs/l6-cat-20261216T081151Z/results.txt`).

## #1054: a runtime-only wait on a later row never gates a build (2026-12-16)

A ring of waits is broken the way Portage's `_serialize_tasks` breaks it: every edge counts first, then the post-merge ones go, then the runtime-only ones that still close a ring. A package that is only needed at runtime does not stop a build and installs afterwards. Until now only stage builds did this (`PORTUALE_STAGE_BUILD=1`); now every run does, and only for the rows that stay in a ring after the post-merge waits are gone, so a runtime wait outside every ring is kept. The unit tests pin the three cases (the cut in the plan, the cut only inside a ring, the post-merge wait going first). What this does not prove: a normal `emerge` of a real ring, which no run has yet shown.


## #1060: Portage 3.0.83 to 3.0.84 (2026-12-18)

Portage 3.0.84's 232 upstream commits were screened into 159 relevant prompts and 73 excluded, then ported across the version/pin and vendored-runtime foundation, parallel resolver/binpkg/observability/preserve-libs/EAPI/unmerge/scheduler/backtracking waves, and the `--cycle-break` wave (including the brush-5.2 runtime back-port and the charter-2a bootstrap precedence). The release ships as 300.84.0 with the `portage-3.0.84` reference pin. What this proves: the full Rust workspace and pmtest contract suite are green (`LLM/tools/gate.sh`, 5415 workspace tests, full contract suite 5247 passed, 3 skipped, 2 xfailed, 1 xpassed), the L0 resolver bed run `l0-20261218T151946Z` has 0 unexplained findings and 0 invariant violations over 120 probes, the merge-path gate run `l1-20261218T154338Z` merges `sys-libs/glibc` and `app-shells/bash` on Portage and Portuale with 0 hard findings and 0 failures introduced, and the musl smoke test passes. What it does not prove: the container's reference Portage is still 3.0.83 (so the intentional 3.0.84 `||`-alternative perl co-upgrade and saved-environment changes are bounded in pmtest `6e2f6e7`), a live root cgroup hierarchy on this unprivileged host (the historical root oracle captures remain the record), cgroup accounting for the embedded brush shell (#1061), or `--sysroot` (not implemented; merge-wait treats SYSROOT as the running root).


## #1068: a replaced package's consumers are not rebuilt (2026-12-19)

An installed package that only a replaced package needed (`kwin-x11`, needed by the installed `plasma-meta-6.7.5` but not by 6.8.4) is no longer scheduled for a slot-operator rebuild, so it can no longer pull a version pin (`=libplasma-6.7.6*`) that clashes with the update. What this proves: the pmtest fixture `test_1068_replaced_holder_not_rebuilt.py` fails before the change (rows `rR p1068old`, `lib-2` held back) and passes after it for `@world` and for an atom target, and the expected plan `[qt-2, lib-2, meta-2]` is what Portage's `ResolverPlayground` returns for the same tree. What it does not prove: that the real `@world` run merges; #1069 covers the removal-orphan check that refused it next.

## #1069: the removal-orphan check models the end state of the plan (2026-12-20)

A package that only a replaced package kept (`kwin-x11`, kept by the installed `plasma-meta-6.7.5`) is a removable orphan when a blocker unmerges what it needs, so the plan lists it as `[uninstall]` instead of being refused. What this proves: the pmtest fixture `test_1069_replaced_holder_orphan_unmerged.py` was refused with `Cannot install ... without leaving` before the change and passes after it for `@world` and an atom target (`qt-2`, `meta-2` merged, `old-1` then `sens-1` unmerged). What it does not prove: Portage compatibility. Portage leaves the consumer installed with a missing dependency; portuale differs on purpose (charter property 1), and the backlog entry notes that we may later go back to Portage's plan.

## #1073: the `[uninstall]` rows of a merge plan are executed (2026-12-20)

A merge run now unmerges every package its plan lists as `[uninstall]`: a soft-blocked package right after its blocker owner merges, and a removable orphan before the package it held, in the order the plan printed (under `--jobs`, after every build has landed). Before, the host `@world` update merged 934/934 with rc 0 and left `qtsensors`, `plasma-login-sessions` and `kwin-x11` installed, `qtsensors` beside the `qtbase` that blocks it. What this proves: the pmtest file `test_1073_uninstall_rows_are_executed.py` does real merges into a temporary root for a soft blocker and for the #1069 orphan shape, on the serial source loop, the `--jobs=2` scheduler and the mixed `--usepkg` loop; all six failed before the change (the blocked package's VDB entry was still there) and pass after it, with the blocker owner installed and the removed packages' VDB entries and files gone. Unit tests pin the loop rules: a row runs in plan order, is skipped when its owner failed under `--keep-going`, and its own failure drops nothing. The glibc+bash merge gate still passes on both VDB backends. What it does not prove: `--resume` after a failure before an `[uninstall]` row (the resume list keeps only merge rows, #1074), the remote binary plan (#1075), and a rerun of the real host update.

## #1077: a binary bound to a binary-only sub-slot gives way (2026-12-20)

A conflict instance that only a binary provides now carries its own sub-slot, so the binaries built against it are seen as its pullers, the unsatisfied-probe masks them and the plan takes a build bound to what stays installed. On the container `kde-plasma/kup-6.8.4` build 3 (bound to the binary-only `libgit2:0/2.0`) was kept while libgit2 stayed at 1.9; the plan now reinstalls build 2, as Portage does. What this proves: pmtest `test_1077_binary_only_provider_build.py[2]` was red (`[binary rRg] p1077app-1-2` and a `p1077lib-2-1:0/::` skip block) and is green, with the same row Portage 3.0.84 gives on those files; `[1]` stays empty on both; the unit test `build_slot_conflict_reads_a_binary_only_instance_from_its_entry` was red (`("", "")`). The host plan lists `kup-6.8.4-2`. What it does not prove: the extra `pkgcruft-git-0.0.5-r2-2` reinstall over a build-time-only binding is #1081.

## #1078: a stale binding rebuilds its own slot only (2026-12-20)

The slot-operator replace set now remembers, per package, the installed slots whose binding is stale; the walk seeds `cat/pkg:slot` and flips only those instances to a rebuild, as Portage's slot-atom keying does. On the container the plan no longer reinstalls `postgresql-19.0-6`, `postgresql-18.7-6` and `rust-1.100.0-1` for the stale `openssl:0/3=` of `postgresql:17` and `rust:1.98.1`. What this proves: pmtest `test_1078_stale_binding_rebuilds_only_its_slot.py` (slot atoms in the world file, and slot 17 reached through a consumer) was red with an `rR p1078db-18.1:18` row and is green with the single `rR p1078db-17.1:17` row Portage 3.0.84 gives on those files; the unit test `replace_set_keeps_the_slot_a_stale_binding_was_found_in` pins the merge rule. What it does not prove: that rebuilding the stale slots themselves is wanted. The host plan now builds `postgresql-17.12:17` and `rust-1.98.1` from source, which Portage does not list; that is #1082, an owner decision. Two corpus entries now quote the slot atom (`test_debug_resolver_trace_stage5_rebuild_summaries`, `test_oracle_slotop_required_use`), as Portage would; they are not blessed yet.

## #1079: an upper bound vetoes a slot-operator rebuild (2026-12-20)

`replacement_accepts` no longer skips an atom because the installed provider matches it: an upper bound such as gimp's `<media-libs/gexiv2-0.15.0` vetoes a rebuild for gexiv2 0.16. The replacement parents are the installed version's ebuild and every newer visible ebuild in its slot, and an `||` arm chosen only through the installed package does not constrain, which keeps the #698 co-upgrade cases. What this proves: the unit test `replacement_accepts_keeps_an_upper_bound_the_installed_provider_matches` was red and is green, and the portage-repo unit tests (including `tests_p698`, `tests_consumer_or_view`, `tests_consumer_pin_conflict`) pass. What it does not prove: a fixture-level red. On small fixtures the extra rebuild was dropped later as identical to the installed package, so no pmtest pin discriminates; the host gimp row was already gone after #1077 and #1078.

## #1080: the `causing rebuilds` block names an upgraded consumer again (2026-12-20)

Since #1068 the display scan used the live reachable set and lost `socb-2` from `socfoo-2 causes rebuilds for:` on `test_oracle_slotop_complete` and `test_oracle_slotop_runtime_pkg_mask`; a consumer this run upgrades is now in the same-slot arm's scope, for the display pair only. What this proves: the bisect pins the loss on `e30656d9`, main and the fixed branch print both parents, and `ResolverPlayground` on the upstream test lists B-2 and D-1 under foo-2. Both corpus entries match again with no bless.

## #1089: a package.mask-hidden installed provider is replaced and its holders rebuilt (2026-12-21)

When an installed holder carries a built slot-operator atom (`lib:0/2=`) that matches no visible version because `package.mask` hides the installed provider, the default solver now loosens the atom to the plain slot, picks the visible version and rebuilds the holder, as Portage does (`UD lib-1`, `rR app`). Two places kept the masked instance: the outcome fallback chain and the `minimize_children` prediction that pre-pins same-cp siblings as `AlreadyInstalled`; both share `installed_hidden_by_package_mask`. What this proves: pmtest `test_1089_masked_installed_provider.py` was red and is green with no xfail, the L0 bed run `l0-20261221T183606Z` stays at 672 explained and 0 unexplained, the full pmtest suite has no failure and the unit run has one unrelated failure, a stale `3rdparty/portage` checkout (#1101, withdrawn). What it does not prove: the glibc+bash merge gate (a resolver change, not a merge-path change) or the pubgrub solver, which already planned `R app`.

## #1074: `emerge --resume` recomputes the removals of the interrupted plan (2026-12-21)

An interrupted plan with `[merge qt-2]` then `[uninstall sens-1]` no longer ends with both installed after the resume: `run_resume` recomputes the blocker and orphan removals over the loaded merge rows against the current tree and vdb, so a blocker that left the tree removes nothing and a blocker introduced after the failure is removed. Saving the rows was tried and discarded: a saved row can be stale when the tree, an overlay or the configuration changes between the failure and the resume. The file keeps merge rows only, as Portage does, and a diagnostic key `planned_removals` makes the resume say when the recomputed removals differ from the original plan. What this proves: the three pins of `test_1074_resume_keeps_uninstall_rows.py` (red before, green after), the unit tests of `resume_blockers.rs` and of the notice, the full pmtest suite and the unit run without failure, and the glibc and bash merge gate in two passes (merged 2/2, 0 hard, 0 unexplained). What it does not prove: that the saved merge rows are still valid against the current tree (#1102), or the ordering of hard blockers and the parents of a blocked package outside the world closure (#1103).

## #1070: the host `@world` pretend ends without slot conflicts (2026-12-21)

The three slot conflicts of the 2026-12-20 entry (`openssl`, `libjxl`, `go`) are gone: `/Portuale/bin/portuale emerge -puDvN --with-bdeps=y --getbinpkg=y @world` on this container plans 0 packages with backtrack 6/20 and prints no conflict. The fixes are those named in the entry (the build-time-only pin rule for `go`, #1071 for the other two); the host updates since then removed the rebuilds the entry listed as left over. What this proves: one pretend run on the updated host. What it does not prove: a plan that still has work to do; the pins of #1070c and #1071 cover the mechanisms, and the host has no pending update left to exercise them.

## #1067: the exit 255 without a message stays open, with a cause narrowed (2026-12-21)

A local `portuale emerge` has no exit 255 (a panic exits 101, a signal 128+n through ssh); the only 255 in the code is the remote preflight. 255 is also what `ssh` returns for a transport error, and the fs-test step ran the merge through ssh with no keepalive and no separate log of ssh's messages. What this proves: the code cannot produce that rc on the local path. What it does not prove: that ssh dropped; the container logs of the window are not readable from here. #1104 makes the next occurrence name its side.

## #1066: the glibc/gcc "merge list cannot proceed" was a ring, not a resume bug (2026-12-21)

The log of 2026-12-17 shows glibc (row 1) never dispatched in the first pass: it waited on gcc, an installed upgrade later in the plan, and gcc waited on glibc. The "Resuming merge" line is the keep-going loop, not `--resume`. `1e7176ec` cuts that wait and pins it with a unit test of the same shape. What this proves: the code path of the log is covered by the fix, by reading the plan's edges. What it does not prove: a run on the original 140-row plan; the plan is gone with the host update, so the next fs-test with a glibc and gcc upgrade is the confirmation.

## #1103: withdrawn after S0 (2026-12-21)

A fixture with a runtime `!!` blocker gives the same plan fresh and on `--resume --pretend`, and the resumed run removes the blocked package after the merge row. Portage's `_validate_blockers` handles a runtime `!!` like `!`. What this proves: the order is not a resume difference. What it does not prove: a run of Portage on the fixture; the playground did not run in the pmtest sandbox. The dependency-added-by-a-tree-change case moved to #1102.

## #1102: `--resume` revalidates the saved rows (2026-12-21)

A row masked, removed from the tree, or given a new unmet dependency after the failure is now dropped with the rows that need it, and a new `REQUIRED_USE` failure or a removal of a needed package refuses the resume. What this proves: eight pins, five of the cases first reproduced on the old binary, the Portage side run in `ResolverPlayground` 3.0.84, and a `--resume --pretend` over every installed package of this host with no unexplained drop. What it does not prove: no merge of a binary row was dropped in a test, cross-`ROOT` `BDEPEND` was not exercised, and the `--keep-going` loop is unchanged.

## #1105: a sub-slot blocker matches only its sub-slot (2026-12-22)

A merge row's blocker candidate used the main slot as its sub-slot, so `!cat/pkg:0/0` matched a `0/1` instance and the plan reported a blocker that does not exist. Pinned by pmtest `test_1105_blocker_sub_slot.py` (`0/1` no row, `0/0` row) and checked with `emerge -p dev-ml/findlib` on an empty `ROOT`; the L0 bed stays at 0 unexplained. Not proven: an installed instance rebuilt at the same version with a changed sub-slot keeps the installed sub-slot as its candidate.

## #1106: a cross-root plan merges a run-time `:=` ring (2026-12-22)

With `ROOT` other than `/`, Portage marks every such edge `cross` and relaxes `runtime_slot_op`; portuale had no such flag and reported `systemd` <-> `pam` as unbreakable. Pinned by pmtest `test_1106_cross_root_slot_op_ring.py`; `emerge -p sys-libs/pam` on an empty `ROOT` plans; the L0 bed stays at 0 unexplained. Not proven: the merge order of the whole ring equals Portage's (the two host plans hold the same rows in a different order), and the pubgrub/resolvo path (#1107).

## #1047: installed running-root packages get no row (2026-12-22)

On the host's stage1 list with an empty `ROOT`, portuale and Portage plan the same 463 rows. The extra running-root rows came from one minimize group holding atoms of both roots. Pinned by pmtest `test_1047_running_root_keeps_installed.py`. Not proven: the merge order of that plan is Portage's (it is not), and the seed-chroot run was not repeated.

## #1107: pubgrub plans the cross-root ring (2026-12-22)

The bridge built its entries without the `cross` flag of #1106. Pinned by pmtest `test_1107_cross_root_ring_pubgrub.py`. Not proven: a cross-root plan through pubgrub in general (its running root is not resolved separately).

## #1108: one build log per package (2026-12-22)

Packaging writes into the build's log. A unit test failed before the change and passes now, for the parallel arm too. Not proven on a real filesystem until the next fs-test run.

## #1061: brush says it has no cgroup summary (2026-12-22)

A one-line warning on a merge run with `FEATURES=cgroup` and `--shell brush`. Not proven on a real cgroupfs; the decision to make the cut permanent is a sweep default.

## #1061 reopened (2026-12-22)

The entry above closed it on a wrong reason: brush's external commands are separate processes. Read from the code; not probed on a real cgroupfs.

## #1110 and #1112: both roots planned, and the merge says where rows go (2026-12-22)

Run-and-build dependencies are planned in both roots. A merge without the running-root opt-in warns before it puts those rows into `ROOT`. Not proven: that the extra running-root rebuilds are all needed (#1111), and a real cross-root build that uses the running root's copy.

## Shorter skipped-update block (2026-12-22)

Under the unchanged `WARNING` line and slot header, portuale prints the missed package with only the USE flag at fault, then `needs:` / `by:` per parent. Pinned by the contract suite; the bed compares identities only and was not run.

## #1113: fixture cache entries (2026-12-22)

The three pins pass in a checkout the host depcache has never seen.

## #1061 closed (2026-12-22)

`--shell brush` puts each external command of a phase in the package's leaf cgroup. What this proves: in a container with its own cgroup namespace and a writable cgroupfs, a source build with `--shell brush` ran the phase's command in `/portage/emerge-4/test-brush_cgprobe-1` while the shell itself stayed in `/`, and the build's CPU summary (3.51s) matched the bash run (3.41s); the glibc+bash merge gate passes on the files, sqlite and redb VDB backends (`LLM/evidence/merge-gate-1061-brush-cgroup.md`). What it does not prove: CPU used by shell builtins and by interpreting the script (not counted by design), memory and I/O figures, a command that forks before it joins the cgroup, or a run under isolation or `userpriv` (`src_*` phases run in bash there). Podman mounts cgroupfs read-only by default, so the existing beds do not exercise cgroup accounting.

## #1114: library tests that failed now and then (2026-12-22)

Four causes, all in the tests: a process-wide environment variable, a process-wide counter, a freed port given to another test's server, and a freshly written script executed while busy. Repeated runs no longer fail. Not proven: the two pseudo-terminal tests, which failed once and are filed as #1115.

`sestante revdep-rebuild -p` no longer reports ELF firmware (#1122): like gentoolkit it checks only executables and files named as libraries, and it honours `SEARCH_DIRS_MASK` and `LD_LIBRARY_MASK` from the environment and `etc/revdep-rebuild/`. On the host where the three `wlanmdsp.mbn` reports were seen, it now reports nothing, as `revdep-rebuild -p` does. Tests: `crates/sestante/tests/revdep_rebuild.rs`.

`sestante dispatch-conf` and `etc-update` follow directory links inside a protected directory (#1124), so `._cfg*` files under `/etc/portage -> /.gentoo/etc/portage` are found. Links are read as if `--root` were `/`, loops end, and a file reached twice is listed once. This differs from `find` in the upstream tools on purpose (owner decision). Tests: `crates/sestante/tests/etc_update.rs`.

The agent allows `mrg --pretend` and `mrg --keep-going` (#1119, #1128) and `revdep-rebuild -p --json` (#1123). A remote preview applies no global updates, writes no news state and keeps no copy of the client's database (pmtest `test_1119_remote_preview_changes_nothing.py`). The remote plan is still resolved against the server's installed packages (#1129).

A remote `mrg --getbinpkgonly` run, preview and real, resolves against the client's installed database, world files and preserved libraries (#1129), and applies no package moves to the server. Tests run with the server `ROOT` and the client root apart (pmtest `test_1129_remote_resolve_uses_client_state.py`).

Remote-run residues: rows name the client's root (#1136), `--remote-binpkg` reads only the client's `profile.env` (#1135), a preserved library gone on the client is not rebuilt for (#1134), and `--remote-edb` holds the server's index cache (#1132), which an agent job may not choose.

The agent no longer answers a `cancel` or `kill` with success and then lets the job run (#1138): both wait until the command holds the terminal. Tests in `crates/portuale-agent/tests/runner.rs` start the job through a slow wrapper.

The agent admits `euse` with one mode and one `-p` atom, `eix-update -q` and the two `eclean`s, and no option that takes a path (#1121); raw input waits for a new job's command to hold the terminal (#1140). Pins in `allowlist_pins.rs`.

`sestante eclean-dist` and `eclean-pkg` read `/etc/eclean/*.exclude` and delete nothing when a line cannot be read (#1141); `eclean-dist -d` keeps the distfiles of installed versions. The agent decides a forced kill by the applet name in both spellings (#1143).

`sestante eclean-dist` deletes a distfile only when it knows no ebuild wants it (#1144): metadata from md5-cache or depcache, else every `Manifest` name is kept, else it refuses. Installed versions gone from the tree keep their files (#1145).

`sestante profile {show,list,set}` replaces the eselect profile module (#1120); `list` and `show` are byte-identical to `eselect --colour=no` on the development host, and `set` never leaves the system without `make.profile`. `eclean` refuses when a repository or package directory cannot be read (#1146).

`PORTAGE_ELOG_*` set in the profile or `make.conf` now works (#1116), tested on source merge, binpkg merge, `ebuild merge`, `emerge -C`, custom command and mail. The sestante query applets warn about unreadable paths (#1148), and the two that delete from the tree list refuse. `eixprofile` walks profile parents with the same code as the resolver (#1149). Proof: `cargo test --release` rc 0 and the pmtest `elog` tests; the full contract suite was not run.

Hard links in an image stay hard links after a merge (#1117), the declared `SLOT` is kept (#1118) and the `CHOST`/`SLOT` notice reaches elog (#1125). Proof: unit and contract tests, and the glibc+bash merge gate on the files, sqlite and redb backends, merge and re-merge, all rc 0 (`LLM/evidence/merge-gate-backlog-open-1222.md`).

The slot-operator replace set and reverse-dependency pins are kept per root (#1111), and the update probe's replaced packages read `r` (#1109). Proof: probed against Portage 3.0.84, `cargo test --release` and the full contract suite (5347 passed, no failures). The L0 bed had not run at this commit.

The owner's decisions on the agent and remote items are in (#1130, #1133, #1142, #1147, #1155, #1156). Proof: `cargo test --release` (5521 passed) and the full contract suite (5355 passed, no failures); after the last `eclean-dist` change only the sestante tests ran again (991 passed). The L0 bed on the resolver work before it: 672 allowlisted, 0 unexplained.

A remote `mrg` applies package moves on the client (#1131): the preview changes nothing and plans the same packages as the real run. Proof: `test_1131_remote_applies_package_moves.py`, `cargo test --release` (5522 passed) and the full contract suite (5361 passed, no failures), all over the local transport; no ssh client was tried.

The agent's update class admits `--complete-graph` (#1166, ponte request). Proof: the new allowlist example failed before the change; the `portuale-agent-proto` and `portuale-agent` tests pass. No end-to-end agent job was run.

A remote `mrg` can remove packages (`--unmerge`, `--depclean`) from the client's own state and update `@world` through the agent (#1167, #1168). Proof: new contract tests, `cargo test --release` (5528 passed) and the full contract suite (5378 passed, no failures), all with temporary roots over the local transport. No ssh client and no container bed were tried. Until #1170 is closed, a remote depclean can remove a package installed by `mrg`.

A remote install records the requested atoms in the client's world (#1170), so remote depclean keeps them. Proof: `test_1170_remote_world_record.py` failed before the change; `cargo test --release` rc 0 and the full contract suite (5388 passed, no failures), local transport only.

`mrg --remote-list-ledger` prints a client's ledger (#1169). Proof: a contract test that installs remotely and then lists, `cargo test --release` (5537 passed) and the full contract suite (5389 passed, no failures), local transport only.

`emerge --onlydeps` merges what it lists (#1172): the requested package is left out unless another package of the plan depends on it. Proof: 15 contract cases on temporary roots (13 of the first 14 failed before the change), `cargo test --release` (5537 passed) and the full contract suite (5404 passed, no failures). No container bed; no merge-path file changed.

`emerge --onlydeps` ignores the blockers of the package it leaves out (#1175), so that package no longer removes or blocks anything. Proof: contract cases on temporary roots compared with Portage 3.0.84, `cargo test --release` (5537 passed), the full contract suite (5429 passed, no failures) and the L0 bed (672 explained, 0 unexplained, 0 invariant violations). No L1 bed and no glibc and bash gate; no merge-path file changed.

An unsolvable blocker stops a real run even when no merge list was asked for, and `--keep-going` no longer merges the owner of a blocker whose replacement or removal failed (#1176). Proof: 70 contract cases on temporary roots (44 of the first 58 failed before the change), `cargo test --release` (5537 passed), the full contract suite (5499 passed, no failures), the L0 bed (672 explained, 0 unexplained) and the glibc and bash gate (six cells, rc 0). No L2 or L3 bed; `--keep-going` not compared with a live Portage run.

## Upgrade before the blocker owner (#1180, 2026-12-23)

`test_1180_upgrade_before_blocker_owner.py` (pmtest `4810ef0`, 44 cases,
18 failing without the fix) shows that the merge which removes a blocked
version is listed and run before the package that blocks it, whichever is
named first, and that a failed upgrade no longer leaves both installed. The
order is Portage 3.0.84's (`_validate_blockers`, `_serialize_tasks`). Full
cargo and contract suites passed; L0 had 0 unexplained and no moved plan row.
The glibc and bash gate was not run (no merge-path file changed), and `!!` on
the running root is still merged with the overlap (#1183).

## No strong-blocker overlap on the running root (#1183, 2026-12-23)

`test_1183_running_root_strong_blockers.py` (pmtest `89e2293`) shows that on the
running root a plan needing a `!!` overlap is refused with nothing merged or
removed, locally, on `--resume` and through `mrg`, while an upgrade that merges
first, a weak `!` and another `ROOT` still work. The tests declare a temporary
root as the running one; no run against the real `/` was made. Full cargo and
contract suites passed; L0 had 0 unexplained. No merge-path file changed, so
the glibc and bash gate was not run.

## Failed removals and refusals are reported (#1181, #1182, 2026-12-23)

`test_1181_failed_removal_is_reported.py` and
`test_1182_refusals_say_why_and_hold.py` (pmtest `ffb7c47`) show that a removal
that fails ends the run with a message and rc 1, that `--json` names the blocker
of an installed package, and that `PORTUALE_ABORT_PATH=0` no longer lets a real
run go on. The #1181 cases are skipped as root and use the files database only.
Full cargo and contract suites passed, L0 had 0 unexplained, and the glibc and
bash gate passed on files, sqlite and redb.

## `--cycle-break` keeps every dependency of the temporary build (#1191, 2026-12-23)

`test_1191_cycle_break_turned_off_flag.py` (pmtest `f586b4b`) shows that when
turning a flag off would add a dependency or a USE dependency, the temporary
build is not planned, and that the valid breaks still work, including a real
merge and `--resume` on temporary roots. Full cargo and contract suites passed;
L0 had 0 unexplained. No merge-path file changed, so the glibc and bash gate was
not run.

A rebuild masked because it would break an installed reverse dependency no longer
hides the installed package of the same version (#1193): the run keeps it, warns
that the update was skipped, and does not downgrade to an older ebuild instead.

## Saved binary builds, `--usepkgonly=n` and `--root-deps` with bdeps off (#1194, #1195, #1196, 2026-12-24)

Three contract files show that `--resume` installs the saved binary build or
says that it is gone, that `--usepkgonly=n` behaves like no option with both
solvers, and that a binary's build dependencies stay out under `--root-deps`
with bdeps off. Each failed before its fix. The glibc and bash merge gate passed
on files, sqlite and redb, as recorded in the merge-gate evidence file.

## A reinstalled provider keeps a build-time slot binding (#1200, 2026-12-24)

`test_1200_reinstalled_provider_keeps_build_binding.py` shows, with both
solvers, that a provider reinstalled at its installed sub-slot does not rebuild
a package whose only stale `:=` binding is a build dependency, and that a
provider moving to a new sub-slot still does.

## A blocker named by two dependency keys is one row (#1204, 2026-12-24)

`fixture_blocker_named_by_two_dependency_keys_is_one_row` and
`test_1204_duplicate_blocker_row.py` show one `[blocks` row for a blocker in
both `RDEPEND` and `DEPEND`.

## env-update replaces its files instead of rewriting them (#1205, 2026-12-24)

`generated_file_is_replaced_by_rename_keeping_mode_and_link` fails on the old
in-place write. A second name for the old file still reads the old content, the
symlink stays a symlink, and the mode is kept.

## env-update writes nothing outside `ROOT` (#1206, 2026-12-24)

`env_update_writes_nothing_outside_the_root` fails on the old write: a link out
of the root, to a file or to a directory, now leaves the outside untouched.

## pubgrub upgrades no lower slot for a set member (#1203, 2026-12-24)

`pg34_gs_pubgrub_set_member_upgrades_no_lower_slot` and
`test_1203_set_member_slots.py` fail without the fix: with `@world`, only the
top slot is taken; a named atom still upgrades the lower installed one too.

## Two atoms of one package ask pubgrub for one slot (#1207, 2026-12-24)

`test_1207_two_atoms_one_slot.py` fails without the fix: with `>=lib-1` and
`<lib-2`, and `lib-1` installed, pubgrub added `lib-2` in a second slot.

## A build the index names is that file or none (#1201, 2026-12-24)

`a_build_the_index_names_is_not_replaced_by_another_file` fails on the old
lookup, which took a similarly named file of another build.

#1199 and #1209 (2026-12-24): `--depclean --dynamic-deps=n` no longer reads the
live ebuild of every installed package (0.41 s to 0.30 s on the host), with the
same output. The `requires` line of `-pcv` is the same on every run
(`show_parents_line_does_not_depend_on_the_order_of_the_edges`).

#1208 and #1210 (2026-12-24): on the host `-pc` and `-pc gnome-base/gnome-common`
list what Portage 3.0.84 lists. A blocker keeps nothing
(`test_1210_depclean_blocker_keeps_nothing.py`); with an argument an unmet
dependency stops the run only when it names a package about to be removed
(`test_1208_depclean_atom_unrelated_stale_record.py`).

#1211 (2026-12-24): `--prune` and `--depclean` follow dependencies with one walk
(`test_1211_prune_keeps_what_depclean_keeps.py`); on the host `-pc`, `-pP` and
`-pP dev-lang/rust` list what Portage 3.0.84 lists.

## A rebuild that would break an installed package is dropped without a search too (#1197, 2026-12-24)

`test_skipped_rebuild_keeps_installed.py` shows that with `--backtrack=0`, and
when the package is itself the argument of `-uDN`, the rebuild that would remove
a flag an installed package needs is not planned and the skip is reported. It
was planned silently in the first case and ended as a slot conflict in the
second.

## An installed blocker of another slot is still respected (#1231, 2026-12-24)

`test_1231_blocker_of_an_unwalked_slot.py` shows that an installed package's
blocker is reported, with exit 1 and under the installed version that declares
it, also when another slot of the same package is being merged. Before, the run
exited 0 with no block.

**#1232 (2026-12-24).** `test_1232_or_consumer_keeps_the_upgraded_lib.py`: an installed `|| ( <lib-2 z )` with `z` not installed, then `-u lib`, plans `lib-2` and `z` on both solvers, so no installed dependency is left unmet. Portage 3.0.84 keeps `lib-1`; the difference is accepted by the owner.

**#1236 (2026-12-24).** `test_1236_two_linked_conflicts_without_backtracking.py`: two linked slot conflicts plan `x-1` with `z-1` with and without a search; at `--backtrack=0` the plan used to hold `z-2`, which `x-1` rejects, with rc 0.

**#1250 (2026-12-24).** `test_1250_autounmask_suggests_the_double_star.py`: with empty, `-*` or foreign-arch `KEYWORDS`, `--autounmask` proposes `=cat/pkg-1 **` and exits 1, as Portage 3.0.84 does.

**#1227 (2026-12-24).** `test_1227_cycle_break_keeps_both_slots_first.py`: with `DEPEND` on two slots of one package and a cycle broken through one of them, the other slot is merged before the final build.


**#1378 (2026-12-25).** With `FEATURES=binpkg-ignore-signature`, xpak packages from a host named only in `PORTAGE_BINHOST` are offered and merged, like gpkg. By default they stay ignored (#1377, owner decision) and both refusals say how to accept the package.

## The open backlog of 2026-12-25 is closed (#1438, 2026-12-28)

Each entry that was open on 2026-12-25 is fixed, decided or withdrawn, with its
own test where behaviour changed (`test_1164_*` to `test_1468_*`). The whole
contract suite passes, the random dependency trees of the review gave no plan
that breaks a dependency, and L0, L1, L2, L3 and L31 have no unexplained
difference (`LLM/evidence/merge-gate-backlog-atlas-1225-review.md`). Of 234
portage-atlas rows 215 no longer differ; the 12 that do are decisions or checks
that match a looser text, and in 7 the run is now refused, as intended. Left
open: #1462, #1463, #1464, #1469, #1471, #1473, #1474. Not reached: the plan's aim of a smaller main;
production code grew by about 12,000 lines.

**#1472 (2026-12-28).** `test_1472_abandoned_packages_hold_nothing.py`, both solvers: a package that a depclean would remove at the end of the plan does not hold an update and is named; one that `@world`, `@system`, `@profile` or the request needs still holds. `test_plan_world.py` keeps the hold cases with the consumer in `@world`.

## A strict caller umask no longer hides the installed system (#1471, 2026-12-28)

`test_1471_merged_state_is_readable.py`: a merge run under `umask 077` leaves
the database entry, `world` and a new `/etc` readable, and a remote merge does
the same on a client whose shell has `umask 077`. Unit tests in `sestante`,
`portuale-agent`, `portage-util` and `portage-binpkg` pin that what must stay
private asks for its own mode. Not proved here: the glibc and bash test merge
and the container beds, left for the end of the batch; a real ssh client.

**#1469 (2026-12-28).** The agent publishes a job's final state after its last event lines, waiting at most two seconds because a process the job leaves behind keeps the pipe open. `cargo test --release -p portuale-agent --test runner -- done_comes held_open` covers both.

**#1473 (2026-12-28).** `test_plan_world.py` (`test_1473_*`, `test_773_*`, `test_838_*`): `mrg --plan-world` holds nothing for a package a depclean would remove, takes the new provider and names the consumer; it still holds for one a depclean keeps.

**#1474 (2026-12-28).** `test_pubgrub_holds_the_provider_for_a_consumer_in_the_world`: `--solver=pubgrub` names the consumer it holds a provider for, once, and prints no note on roots where nothing is held.

**#1463, not closed (2026-12-28).** The duplicate dependency copy of the pubgrub engine is 8 % of its heap, not the main cost; profile and patch in `LLM/evidence/02.1463/`.

**#1489 (2026-12-29).** `run_build_scheduler_keep_going_builds_dependents_the_installed_copy_serves`: with `--keep-going` and two jobs, a dependent that the installed copy serves is built after the upgrade it waited on fails.

**#1480 (2026-12-29).** `LLM/tools/gate.sh` exits 1 and names the failed steps when any step fails; checked with stub tools, each step failing alone.

**#1478 (2026-12-29).** `test_1478_every_planner_unmerges_a_blocking_holder_the_plan_abandons`: on root `i850d` both solvers and `mrg --plan-world` take `p850tgt-2` and unmerge `p850inst-1`, and the health checker finds no new failure.

**#1479 (2026-12-29).** `test_1479_*` (`test_plan_world.py`): `mrg --plan-world` keeps `p569prov` for consumers inside `@world` and for consumers with a version pin only, names them, and the health checker finds no new failure; a consumer a depclean removes still holds nothing.

**#1477 (2026-12-29).** `test_1477_every_held_provider_is_named.py`: the default solver under `--update` names the consumer of a provider it does not walk, and `--solver=pubgrub` names the consumer that accepts only an intermediate version; roots with nothing held get no note.

**#1481 (2026-12-29).** `test_1481_log_directories_are_closed.py` and `test_1465_*`: a log directory portuale creates is closed to other users, and so is the remote work directory.

**#1492 (2026-12-29).** `test_1492_a_same_slot_sub_slot_update_is_taken.py`: with the provider's revision bump inside the bound sub-slot also visible, `-puD @world` still takes the newer sub-slot as a plain upgrade and rebuilds the `:=` consumer, on both solvers.

**#1486, #1488 (2026-12-29).** `test_1477_every_held_provider_is_named.py`: the default solver's skip warning on root `dual` names both `p569virt-1` and `p838dual-1`, and `-puD` on root `i1477` names `p1477user-1` for the `p1477prov-3` it leaves out.

A consumer that accepts only an intermediate version of its provider no longer pins it at the installed one (2026-12-30). On root `i1477w` under `-u`, `--solver=pubgrub` kept `p1477prov-1` although `p1477user-1` accepts 2. Both solvers now merge 2 and say that 3 is not merged because of `p1477user-1`. Test: `test_1487_a_shallow_update_takes_the_intermediate_version_the_consumer_accepts`.

**#1485 (2026-12-30).** `test_1485_another_or_branch_still_met_holds_nothing` (`test_plan_world.py`): a consumer recorded `|| ( =p569prov-5.42* =p838b-1* )` and `p838b-1` stays installed. `mrg --plan-world` now takes `p569prov-5.44`, names no hold and leaves the consumer alone, both outside the walk and in `@world`.

**#1484 (2026-12-30).** `test_1479_an_abandoned_pin_consumer_holds_nothing`: a consumer nothing needs, with only a version pin, is no longer reported as a stale slot-operator binding, with an ebuild left or without one. `test_1484_an_abandoned_stale_binding_is_still_reported`: one with a stale `:=` binding still is.

**#1483 (2026-12-30).** `test_1483_a_binding_without_an_ebuild_holds_the_provider`: a world consumer with a `:=` binding and no ebuild left keeps `p569prov` at 5.42 under `mrg --plan-world`, as under both solvers, and is named; with a pin on one provider and a binding on another, both providers stay.

**#1482 (2026-12-30).** `test_1482_blocker_owner_slot.py`, both solvers: with `p1231x:2` in `@world`, the unneeded `p1231x:1` and its blocker are unmerged instead of stopping the run. When `q:2` merges, the `t` that the needed `q:1` depends on is no longer unmerged, whether `t` is the blocked package or the one that blocks.

**#1475 (2026-12-30).** `candidates_with_equal_use_and_mask_sets_share_one_allocation`: two candidates with equal effective USE sets, or equal mask sets, hold the same allocation. On the host, `-puDN @world` peak memory fell from 2.65 to 1.56 GB with `--solver=pubgrub` and from 808 to 540 MB with the default solver, with the same plan.

**#1462 (2026-12-30).** `overlapping_or_groups_of_an_installed_consumer_are_chosen_together`: an installed consumer with `|| ( x:1 y ) || ( y x:2 )` is counted as relying on `x:1` and `x:2`, as Portage 3.0.84 does, not on `x:1` and `y`. `overlapping_or_groups_prefer_the_alternative_with_fewer_new_slots`: with nothing installed, `|| ( a b ) || ( c b )` takes `b` alone.

**#1493 and #1494 (2026-12-30).** With `FEATURES=fail-clean` a failed build still shows its `die` message and names the saved log: `a_failed_build_with_fail_clean_still_logs_the_die_message`, `a_cleaned_build_still_reports_the_log_under_the_logdir`, `test_1493_fail_clean_keeps_the_die_message.py`.

**#1495 (2026-12-30).** `test_1495_both_held_slots_are_named`: with two installed slots of one provider, each held by its own consumer, the default solver names both slots and both consumers.

**#1501 (2026-12-30).** `test_1501_requested_reinstall.py`: a requested package held by a pin is reinstalled under both solvers, and `--update`, `--noreplace` and an unasked atom leave it alone.

**#1498 (2026-12-30).** `test_841_a_package_with_no_version_that_accepts_the_hold_is_left_out`: `mrg --plan-world` keeps the provider, drops a world package no version of which can live with it, together with what needs it, names both and leaves no unmet dependency.

**#1497 (2026-12-30).** `test_1485_another_or_branch_still_met_holds_nothing[beside-stale-binding]`: a consumer with a stale `:=` binding is not held for a `||` branch that another installed package already meets.

**#1508-#1511 (2026-12-30).** `mrg --plan-world` and `--check-world` refuse a package atom; the fast plan names a version it passes over and words the left-out message without a request to drop from; a `:=` binding the plan breaks rebuilds its consumer even when the tree no longer names the provider (`test_plan_world.py`).

Two held slots of one provider are now judged one by one by the default
solver: each keeps its own consumers, neither ends in a slot conflict, a
package that needs a held provider is named with its holder instead of
being called masked, and a held package still gets the USE rebuild asked
for.

A held package stays explained and rebuildable: both solvers name the
consumer that holds it and keep the rebuilds the request asks for, the
fast plan names every version it passes over, in text and in JSON, and a
note about one slot no longer mentions another.

The held-package work now covers both solvers: pubgrub honours --changed-deps, --changed-slot and --newrepo, names the package whose update a holder stops, and the holder lines describe the version that was skipped. Tests that bypass the repos filter pin their repo set, so they no longer read the host configuration.

**#1519-#1522 (2026-12-31).** `test_1519_changed_deps_report_every_solver.py`, `test_1520_masked_installed_version_is_not_rebuilt.py`, `test_1521_rebuild_options_with_binaries.py` and `test_1522_a_hold_is_told_once.py`: both solvers report the same changed dependencies, no rebuild option plans a masked version or a binary that keeps the difference it asks to remove, and a held update is told once with its cause, the package it stops and the command.

A command that unmerges more than it must is worse than no command (2026-12-31, #1523 to #1525). The default solver proposed four packages where one holds the update, one of them the package the user wanted updated. The commands now name only the consumers with no route, by the same rule the co-upgrade uses, and a hold told by the conflict warning alone carries one too. The warning itself still lists every consumer. Plans are unchanged; contract tests run both solvers.


**#1530 (2027-01-02).** `test_1530_build_directory_lock.py`: a merge, serial or with two jobs, waits for a held build directory, keeps the files in it and then installs. The glibc and bash test merge and L0 passed. It does not show that a portuale and a Portage run exclude each other (#1531).

**#1528 (2027-01-02).** `test_1528_installed_dependency_without_asked_flag.py`: an installed package built without the asked USE flag does not meet a build dependency, and its rebuild is merged before the consumer, with both solvers. With the check removed no plan is found.

**#1531, #1532, #1535-#1537 (2027-01-02).** Portuale and Portage can now wait for each other. The new lock excludes an `fcntl.lockf` holder (`ofd_lock_excludes_a_posix_record_lock`, `test_1530`), an unmerge waits for its directory (`test_1532`), and a merge or unmerge waits for the VDB and `world` locks while a phase that merges does not deadlock (`test_1535`). Root runs leave what they write with Portage's owners and modes (`test_1536`) and fetch distfiles as `portage` under `FEATURES=userfetch` (`test_1537`). The tests hold the locks themselves: no run of Portage against portuale was made. A Portage tool started from a package hook that wants the VDB lock waits for ever.
