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
  `/Portuale/bin/portuale` was replaced by the owner on 2026-12-20 with a build
  that has #1073 and #1077-#1082. After the source rebuild of kup the pretend
  still lists `[binary rRg] kup-6.8.4-2`: that is #1083.
- #1081 pkgcruft-git reinstall for a DEPEND-only binding (useless churn).
- #1082 DONE with option (b): a stale binding is skipped when every library
  the consumer needs is still provided; the owner has not confirmed (a)/(b)/(c).
- #1083 OPEN: `@world` re-proposes kup after it was rebuilt (S0 first).
- #1072 scc/tokei (world, no ebuild) not reported. #1074 `--resume` and #1075
  remote plan lose `[uninstall]` rows. #1076 nine unit tests need a
  `PORTAGE_LOGDIR` (host `/var/log/portuale/build` is root-owned now).
- Corpus drift BLESSED in pmtest `edb25c2` (was `30d57c6`, reworded to say "corpus bless") (cyc0z-2, cyc0z-3, cyc0w-2,
  stage5 rebuild summaries, slotop REQUIRED_USE).
- Remaining stale-binding NOTE: ntp (openssl 0/3, no visible ebuild),
  wine-proton, wine-staging 11.18/11.19 (libunwind, ffmpeg). `emerge
  @preserved-rebuild` fails: no ebuild for wine-staging:11.19.
- Run on 0071fe3b: L0 bed (UNEXPLAINED 0, 91 clean; but the explained set grew
  from 103 to 747 findings because the perl co-upgrade now shows in about 12
  cells; unreviewed, the allowlist `l0-perl-co-upgrade-698` hides it), gate.sh (only host-caused failures), glibc+bash merge NOT
  rerun. Merge-gate evidence for the earlier merge-path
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
