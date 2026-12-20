# Handoff 2026-12-20: update this container with portuale in one run

Written 15:15 UTC at the owner's request (stop spending until the session
reset at 15:20 UTC = 16:20 local). Branch `fix-1068-1069-replaced-holders` in
both repos, nothing pushed.

## Goal (owner grant, memory `container-update-1070-grant`)
`sudo portuale emerge -uDvN --with-bdeps=y --getbinpkg=y @world` must update the
container fully in one run and leave it working. Agents implement, the
coordinator verifies and commits, no push.

## Done
- The real update ran: 934/934 merged, rc 0 (binary `/Portuale/bin/portuale`,
  copied from `target/release` at commit d543bdd0; the previous one is
  `/Portuale/bin/portuale.pre-1070`). Log `/var/tmp/update1070.log` (tmpfs).
- #1068 replaced-holder rebuilds, #1069 end-state orphans (kwin-x11 and
  qtsensors uninstalled), #1070 bug A (binary build identity), bug B (stale
  binary in a conflicted slot, binhost siblings), first-walk and build-time pin
  fixes (#1071), #1073 `[uninstall]` rows now executed by the merge.
- Not yet committed before this handoff, now committed as WIP: #1077 (binary-only
  provider keeps its sub-slot, fixes kup picking build -3 bound to libgit2 0/2.0),
  #1078 (stale binding rebuilds only its own slot), #1079 (replacement
  accepts every atom), #1080 (display scan keeps the same-slot consumer).
- By hand after the update: `emerge --unmerge` of kwin-x11-6.7.5-r1,
  qtsensors-6.11.2, plasma-login-sessions-6.7.5 (the merge skipped them, #1073).

## Open
- Container state: `/usr/bin/kup-filedigger` needs `libgit2.so.2.0` (kup build -3
  installed, libgit2 is 1.9.8). Fix: install kup build -2 with the NEW binary
  (`sudo /Portuale/bin/portuale emerge -1 =kde-plasma/kup-6.8.4-2`), after the
  pretend shows `[binary rRg] kup-6.8.4-2` only (host pretend with the fixed
  tree gave kup -2, postgresql-17.12, rust-1.98.1, pkgcruft-git -2).
  `/Portuale/bin/portuale` does NOT yet contain #1073+#1077-#1080: copy a fresh
  `target/release/portuale` there first (`cargo build --release`).
- #1081 pkgcruft-git reinstall for a DEPEND-only binding (useless churn).
- #1082 OWNER DECISION: stale-pin arm builds postgresql:17 and rust:1.98.1 from
  source (they work: openssl-compat gives libssl.so.3). Options in the entry.
- #1072 scc/tokei (world, no ebuild) not reported. #1074 `--resume` and #1075
  remote plan lose `[uninstall]` rows. #1076 nine unit tests need a
  `PORTAGE_LOGDIR` (host `/var/log/portuale/build` is root-owned now).
- Corpus drift, NOT blessed: cyc0z-2, cyc0z-3, cyc0w-2 (`USE="-foo bar"`
  order; comes from main 506411be, matches Portage `_cycle_break_hint`, safe to
  bless); `test_debug_resolver_trace_stage5_rebuild_summaries` and
  `test_oracle_slotop_required_use` (slot-atom seed from #1078, believed right).
  Bless only in pmtest's commit, after reading the drift.
- Remaining stale-binding NOTE: ntp (openssl 0/3, no visible ebuild),
  wine-proton, wine-staging 11.18/11.19 (libunwind, ffmpeg). `emerge
  @preserved-rebuild` fails: no ebuild for wine-staging:11.19.
- Not run: `LLM/tools/gate.sh`, the L0 resolver bed
  (`differential-test-bed/run/l0-resolver.sh`, required after resolver
  changes), the full pmtest suite. Merge-gate evidence for the earlier merge-path
  changes is in `LLM/evidence/merge-gate-fix-1068-1069-replaced-holders.md`.
- Known host-caused failures (ignore): `test_emerge_option_errors_are_argparse_lines_like_portage[...]`,
  `nofetch_on_a_package_with_nothing_to_say_prints_nothing`, `argv0_dispatch`,
  `the_summary_says_what_was_not_checked` (broken `steam-overlay` repos.conf
  entry on stderr), plus the nine #1076 tests; `make_globals` fails on main too.

## Commits (both repos, newest first, pmtest quoted by portuale)
portuale: this WIP commit, 484abbb6 (#1073), d543bdd0, e0fa07c0, 11f7dc46,
57b5ecbe, e30656d9. pmtest: see `git log` on the same branch.

## Next command
```
cd /home/vivo/repo/PORTUALE/portuale && cargo build --release && \
sudo target/release/portuale emerge -puDvN --with-bdeps=y --getbinpkg=y @world
```
Then: copy the binary to `/Portuale/bin/portuale`, run the update for kup -2,
run the L0 bed, then `LLM/tools/gate.sh` (through `scoperun.sh`).
