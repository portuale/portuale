# crates/portage-repo/src/resolve/feedback/running_plan.rs

## fn mend_running_root (#1159)
The walk resolves both roots at once, but masks, slot conflicts and the pullers of a package are keyed by `cat/pkg` without the root. Of 4000 random trees for two roots about 190 plans built a package without its build dependency or broke an installed one of the running root. Keying every step by root would touch the whole resolver. The running root never depends on the target root, so its part can stand alone: when the end-of-plan checks (`unmet_merge`, `running_refusal`) find something unmet, the atoms the target's builds follow (`DepEdge::is_followed`) become a plain one-root request there, with that root's configuration and sets, and its rows go first. Nothing changes for a plan that holds.
What is installed in the running root and good enough stays, as in the first walk (#1047); `--emptytree` is tried first and given up when it breaks something. Real case, 2026-12-28: `emerge @world` for an empty ROOT planned `app-misc/mime-types` on `/` without `nginx`, which the installed `www-servers/nginx` needs (#1160). The second resolve takes 0.25 s there.
A second part that unmerges something is not used: `Uninstall` rows are always carried out in the target root (`blockers.rs`).

## fn running_refusal (#1159)
All the installed packages of the running root are protected; the orphan rule of the target root (`pin_hold.md`, `BrokenPackages`) is not applied there. Without sets in the running root nobody is protected.
