# crates/sestante/src/applets/overlay_prune.rs

`overlay-prune` (#1526, owner request and rules, 2026-12-31). User doc:
`docs/sestante-overlay-prune.md`.

## fn verdict

Owner rules: the package is the unit; "same or higher" counts as overtaken;
`.keep` wins; slots are ignored unless `--by-slot`; the replacement must cover
the keywords. Live and unkeyworded ebuilds are never overtaken.

## fn load

`portage_repo::repo_aux_metadata` is not used: with no provider registered it
returns a stale cache entry as it is, and this applet deletes. sestante cannot
run the depend phase, so a missing or stale entry keeps the package. The
depcachedir rung (`depcache_aux_metadata`) is not read.

## fn replacement

A version masked in the primary's `profiles/package.mask` does not count: it
may be waiting for removal. Profile and user masks are not read.

## fn offers_flags

fs-test run `/Portuale/2027-01-01T02:00:04-00:00/seed-desk`:
`dev-vcs/python-gitlab-5.6.0` was installed from the overlay with
`python_targets_python3_14`; the plan saw only the main ebuild of the same
version (3_12/3_13) and `@world` failed on `REQUIRED_USE`. Version and
`KEYWORDS` alone call such a copy overtaken. That `overlay-prune` removed the
overlay ebuild on that host is inferred, not confirmed. A flag the primary
dropped also keeps the package: keeping too much is undone by hand.

## fn hold_needed

Dependency words are read flat, conditionals and `||` arms included, and USE
dependencies are not compared, so it keeps more than needed rather than less.
Only the primary is looked at, not third repositories.
