# Backlog tasks — sestante

`sestante` is the companion program of portuale: one multicall binary that carries the
small Gentoo tools (the `q*` family, `equery`, `eix`, `eclean`, `etc-update` and so on) as
applets. Plan: [`09.857-sestante-multicall.opus.md`](09.857-sestante-multicall.opus.md).
Numbers are global with `backlog-tasks.md` (`doc_status_check.py` scans both).

## Tier 9 — sestante (filed 2026-11-29)

857. **OPEN — Sestante skeleton and sub-project 1: installed-package queries (filed 2026-11-29).** New crate `crates/sestante`, multicall front-end (`sestante <applet>` or a symlink named after the applet), common options `--vdb=`, `--host=`, `--json`, `--root=`, and the applets qlist, qfile, qsize, qcheck, qdepends, quse, qgrep, qpkg, qatom, qwhich, qlop, genlop, equery, euse, epkginfo, enalyze. Same CLI as the originals; behaviour from the charter, the PMS and the VDB format. Code taken from portage-cli is attributed (`THIRD-PARTY.md`). Plan: `09.857-sestante-multicall.opus.md`. Premise: n/a — a companion tool the owner asked for, not one of the charter's installation-health properties.
858. **OPEN — Sestante sub-project 2: repository and tree search (filed 2026-11-29).** eix, search, qsearch, eshowkw, ekeyword, qkeyword, imlate, ebump. Needs the repo and md5-cache layer; eix needs its own cache. Blocked by #857 (skeleton). Tier 9. Premise: n/a — a companion tool the owner asked for, not one of the charter's installation-health properties.
859. **OPEN — Sestante sub-project 3: binary packages and Manifests (filed 2026-11-29).** qxpak, qtbz2, qmerge, quickpkg, qmanifest, qtegrity, gemato. Reuse the portuale binpkg code, do not copy it. Blocked by #857. Tier 9. Premise: n/a — a companion tool the owner asked for, not one of the charter's installation-health properties.
860. **OPEN — Sestante sub-project 4: configuration and maintenance (filed 2026-11-29).** etc-update, dispatch-conf, eselect, env-update, emaint, eclean, eclean-dist, eclean-pkg, eread, elogv, revdep-rebuild. These write to the system: each needs the merge-path safety review of `AGENTS.md` step 8 and a decision on what portuale already owns (`env-update` and `ebuild` exist in `crates/portuale`). Blocked by #857. Tier 9. Premise: n/a — a companion tool the owner asked for, not one of the charter's installation-health properties.
861. **OPEN — Sestante sub-project 5: heavy and external-service tools (filed 2026-11-29).** catalyst, crossdev, emirrordist, mirrorselect, ebuild. Decide per tool whether it is an applet, a delegation to portuale, or a non-goal, before any code. Blocked by #857. Tier 9. Premise: n/a — a companion tool the owner asked for, not one of the charter's installation-health properties.
