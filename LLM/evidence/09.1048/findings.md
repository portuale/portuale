# #1048: pretend of perl loses ${T}

## Root cause
`run_pretend_pass` (`crates/portuale/src/emerge_build/pretend_pass.rs`)
ran every pending entry on its own thread (`--jobs 4`) with no regard for
the build directory. Two entries of the same `cat/pkg-version` (one
package merged for two roots, e.g. perl at `/` and at `ROOT`) map to the
same `${PORTAGE_TMPDIR}/portage/<cat>/<pf>`. Each pretend starts with
`clean` (`rm -rf "${T}"`, phase-functions.sh `__dyn_clean`) and its own
`create_directories`, so the slower one (perl's `pkg_pretend` has a
`has_version` chain and an optional 20 s countdown) had `${T}` removed
under it and `___save_and_filter_ebuild_env` failed.
Portage takes the `EbuildBuildDir` lock around each pretend
(`3rdparty/portage/lib/_emerge/Scheduler.py` `_run_pkg_pretend_one`
~1112, `lib/_emerge/EbuildBuildDir.py` `async_lock` 42-90).

## Reproduction (chroot /var/tmp/b859/b1/seed)
The unpinned list (perl 5.44.0, one perl entry) passes before and after:
the cell's tree picked perl-5.42.2 and we could not rebuild its plan.
Pinning `=dev-lang/perl-5.42.2` in front of the list makes the plan hold
perl twice (`UD` at `/`, `N` at `/tmp/stage1root`); with the old binary
the pass printed `Running pre-merge checks for dev-lang/perl-5.42.2`
twice with `mkdir: cannot create directory 'build-info': File exists`
and `find: '/var/tmp/portage/dev-lang/perl-5.42.2': No such file or
directory` (same shared-directory symptom); with the fix none of that and
no pretend failure. The cell log also shows the perl line twice.

## Unverified
- That the cell's plan really held perl for two roots (its plan is not
  captured); the log's duplicate line and the mechanism match.
- A related build-pass race remains: with such a plan the build pass also
  builds both entries in one directory (`Emerging (1 of 104)` and
  `(2 of 104)` both xz-utils, `rmdir ... No such file`). Not fixed here.
