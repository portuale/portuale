# `brush` pin tracking

`portuale` embeds [`brush`](https://github.com/reubeno/brush) (`brush-core`
+ `brush-builtins`) as its Rust-native bash backend for real ebuild phase
execution — see [`agent-context.md`](../LLM/agent-context.md)'s "The bash-execution backend" for why brush at all, and
[`what-this-proves.md`](../LLM/what-this-proves.md)'s "Bash-execution backend" /
"`ebuild --shell bash|brush`" sections for how it is wired in.

`portuale/Cargo.toml` pins `brush-core` / `brush-builtins` **by exact
commit to the thin fork `vivo75/brush`** — upstream `reubeno/brush`
`main` plus the staged [`brush-pr/`](brush-pr/) fixes, nothing else (not a
crates.io release — the published `brush-core 0.5.0` predates
[#1274](https://github.com/reubeno/brush/pull/1274), which the eapi.sh
parser needs, and carries none of the staged fixes). This file records the pin and the periodic re-pin
checklist. **Keep it current whenever the pin changes** — and keep its
`[brush]` entry in **`3rdparty/repos.toml`** (the flat,
machine-parseable registry of every third-party ref this fork tracks,
portage's own upstream base included) in sync too.

## Current pin

> **2026-09-01**: dropped the `vivo75/brush` fork and moved to upstream
> `reubeno/brush` `main` (the two fixes the fork carried were resolved).
> **2026-09-05**: back on `vivo75/brush` — as a *thin* fork this time,
> not a divergent one: its `main` is upstream `reubeno/brush` `main`
> **plus the still-carried [`brush-pr/`](brush-pr/) fixes** (three of
> six as of 2026-11-15), nothing else.
> Merge upstream into it periodically; drop it again once the PRs
> land.

| | |
|---|---|
| Repo | `https://github.com/vivo75/brush` (thin fork of `reubeno/brush`) |
| Rev | `7ecc886588dd436113747c8768b40afd811662f3` |

`7ecc8865` = `reubeno/brush@1d4a77fb` + the fixes still carried
(fix 02 `f3bf115c`, fix 04 `07a3723a`) plus fix 05's regression
coverage (`868ff957`). Fix 05's *implementation* is not carried:
upstream's own IFS rework (`411b9a32`,
[#988](https://github.com/reubeno/brush/pull/988) "improve IFS
support") superseded it, and the fork keeps only the `IFS=`/`IFS=:`
regression case that rework did not cover. Three fixes landed upstream
since the previous pin and are no longer carried: 01 tokenizer
([#1416](https://github.com/reubeno/brush/pull/1416), `7dc43800`), 03
function pipeline stage ([#1276](https://github.com/reubeno/brush/pull/1276),
`144f2938`) and 06 declaration assignment expansion for `export`
([#1564](https://github.com/reubeno/brush/pull/1564), `e59919d5`); fix
06's `declare`/`local`/`readonly`/`typeset` half is still upstream's
gap (#1280 remains a Draft), so that half stays on the fork. Frozen in
`Cargo.lock` too (`brush-core` 0.5.0 / `brush-builtins` /
`brush-parser`, three
`git+https://github.com/vivo75/brush?rev=7ecc8865…` source lines).

Re-pinned 2026-09-14 (Tier 1, Track B): upstream `main` moved `812336dd`
→ `25bffd54` (reedline 0.51; MSRV 1.95 for the interactive crates only)
and every fix branch was rebased onto it. That re-pin carried three new
fixes over the previous one: 02's quoted-here-tag terminator repair (B1
of `history/backlog_tier_1_sliced.opus.md`), the `source`-parse-error status fix
(B2), and IFS-independent brace expansion (B3). Verified on that pin:
brush's own `brush-compat-tests` 2504 ran, 2023 succeeded / 0 unexpected
failures / 481 known-fail / 29 skipped — one previously-known failure
(`echo ~/{a,b}`) now passes and was unmarked; the ad-hoc eclass sweep
round-trips 2054 functions in all 211 eclasses plus one synthetic
function per quoted here-tag form with 0 failures (same sweep on
upstream `main`: 20 round-trip failures among 1407 functions, 41
eclasses never parsed).

Re-pinned 2026-09-20 (recurring, `backlog-tasks.md` #6): upstream `main`
moved `25bffd54` → `6bada559` (#988 IFS rework, `--` end-of-options,
`kill -0`, e2e suites, uucore 0.12) and every still-needed fix was
rebased onto it. `git range-diff` shows fixes 01–04 byte-identical to
their old commits. Verified on the new pin: brush's own
`brush-compat-tests` 2568 ran, 2099 succeeded / **0 unexpected
failures** / 469 known-fail / 29 skipped (previous pin: 2504 / 2023 / 0
/ 481 / 29); `cargo test --release -p portuale` 542 passed / 0 failed
(incl. the deadlock guard), the whole-workspace `cargo test --release`
1186 passed / 0 failed, `cargo fmt --check` and `cargo clippy --release
--all-targets` clean, and the pmtest contract suite 1737 passed / 3
failed — the three being the pre-existing `--package-moves=n`
pinned-output red on current `main`, reproduced identically with the
pre-re-pin binary and unrelated to brush. The four staged fixes are
still unmerged upstream (checked each branch tip), so the thin fork
stays (a fifth, fix 06 for #94, is staged on its branch since
2026-09-23 and joins at the next re-pin). Backlog #94
(`export ${var}=value` is a silent no-op) is still
unfixed on this pin — upstream's open, breaking
[#1280](https://github.com/reubeno/brush/pull/1280) ("centralize
assignment expansion + overhaul declaration builtins") is its fix path
and is deliberately not carried here.

Re-pinned 2026-09-23 (Phase 6 S4, backlog #94): fork `main` moved
`4edb1f43` → `eb3b6c7b`, carrying fix 06 (declaration builtins
assignment-expand an expanded name; branch
`fix/declaration-assignment-expansion` S1 `dd016ba6` + S2 `38447d84`,
squashed to the house one-commit shape). No upstream movement (still
`6bada559`; #1280 still a Draft). Verified on the new pin: brush's own
`brush-compat-tests` 2576 ran, 2120 succeeded / **0 unexpected
failures** / 456 known-fail / 29 skipped (delta over the 2026-09-20 pin
is exactly the 8 new fix-06 cases plus 13 unmarked known failures);
`cargo test --release -p portuale` green incl. the new
`expanded_name_export_assigns_in_both_backends` guard, the
whole-workspace `cargo test --release` green, `cargo fmt --check` and
`cargo clippy --release --all-targets` clean, and the pmtest contract
suite diffed by name against the pre-slice baseline (see the S4 commit).
The five staged fixes (01–04, 06) are still unmerged upstream, so the
thin fork stays.

Re-pinned 2026-11-15 (recurring, `backlog-tasks.md` #6): upstream `main`
moved `6bada559` → `6a688f19` (230 commits: #1416 here-doc tokenizer
rework, #1276 function pipeline stage, #1564 `export` assignment and
name check, #1552 `ExecutionResult` `must_use`, byte-offset source
locations, many builtin and parser fixes), and fork `main` moved
`eb3b6c7b` → `59e9b380` (merge of `upstream/main`). Three carried
fixes had landed upstream and are dropped from the fork: 01 tokenizer
(#1416), 03 function pipeline stage (#1276) and 06's `export` half
(#1564); 06's `declare`/`local`/`readonly`/`typeset` half stays. Fix
02 is unchanged upstream (#1580 still open, #1706 is its known-failure
case, now passing on the fork and unmarked); fix 04 keeps its shape but
is POSIX-aware, because upstream's `run_parsed_result` still marks every
parse error fatal and a POSIX shell must end on a special builtin's
error. Verified on the new pin: brush's own `brush-compat-tests` 3629
ran, 2777 succeeded / **0 unexpected failures** / 852 known-fail / 41
skipped; `cargo test --release --workspace` in the brush checkout green;
`cargo fmt --check` and `cargo clippy --workspace --all-targets` clean;
portuale `cargo fmt --check`, `cargo clippy --release --all-targets`
(zero warnings) and `cargo test --release -p portuale` (1403 passed)
green. The upstream `ExecutionResult` `must_use` change surfaced one
ignored setup-script status in `ebuild_phases::misc_functions`, now
explicitly discarded with the reason.

Re-pinned 2026-12-03 (recurring, `backlog-tasks.md` #6): upstream `main`
moved `6a688f19` → `b2348594` (18 commits; brush-core 0.6.0 API
migrations) and fork `main` moved `59e9b380` → `cf33d6cc` (merge of
`upstream/main`, no conflicts). No carried fix landed upstream. Verified
on the new pin: brush's own `brush-compat-tests` 3639 ran, 2782
succeeded / **0 failed** / 857 known-fail / 41 skipped (previous pin:
3629 / 2777 / 0 / 852 / 41); `cargo test --release --workspace` in the
brush checkout green except
`interp::tests::futures_for_a_simple_command_stay_small` (784 > 768
bytes), which fails identically on plain `upstream/main` with this
toolchain (cargo 1.98.1) and is not a fork defect. Same session: all
crates updated to latest (`cargo update`, plus the major bumps `fuser`
0.18 → 0.19 and `redb` 4.6 → 5.0.1; the `portage-*` `=` pins are already
the latest on crates.io). portuale `cargo fmt --check`, `cargo clippy
--release --all-targets --all-features` (zero warnings) and the
whole-workspace `cargo test --release --all-features` match the
pre-change baseline by name (17 environment failures — root, mount,
oracle — both before and after).

Re-pinned 2026-12-19 (recurring, `backlog-tasks.md` #6): upstream `main`
moved `b2348594` → `1d4a77fb` (16 commits: `kill` sends SIGTERM by
default, `printf` returns 1 for a non-number, `read` keeps control bytes,
`dirs +N/-N`, CI bumps) and fork `main` moved `cf33d6cc` → `7ecc8865`
(merge of `upstream/main`; the only conflict was `Cargo.lock`, resolved by
taking upstream's). No carried fix landed upstream. Verified on the new
pin: brush's own `brush-compat-tests` 3646 ran, 2794 succeeded / **0
failed** / 852 known-fail / 41 skipped (previous pin: 3639 / 2782 / 0 /
857 / 41); `cargo test --release --workspace --no-fail-fast` in the brush
checkout green except
`interp::tests::futures_for_a_simple_command_stay_small` (784 > 768
bytes), the same failure as on the previous pin, not a fork defect.
`Cargo.lock` also took `rlimit` 0.11 → 0.12.

> The gitignored **`3rdparty/brush/` working checkout** tracks the same
> `main` (`origin` = `vivo75/brush`, `upstream` = `reubeno/brush`). The
> three still-carried fixes are rebased onto `upstream/main` `6a688f19`
> and live on
> `fix/declare-f-heredoc-serialization` (`f3bf115c`),
> `fix/dot-parse-error-status` (`07a3723a`) and
> `fix/brace-expansion-ifs-independent` (`868ff957`, test-only), staged
> for upstream submission. The branches for the three superseded fixes
> (`fix/tokenizer-nested-construct-heredoc`,
> `fix/function-pipeline-stage-deadlock`,
> `fix/declaration-assignment-expansion`) still hold their old commits
> and need no PR. Fix 05's implementation is superseded by #988 and no
> longer needs one.

## The two fixes the fork used to carry

### 1. Brace-less function bodies — `name() [[ … ]]`

bash's function grammar allows the body to be *any* compound command,
including an extended-test `[[ … ]]`. brush's parser only accepted
`{ … }` / `( … )` / `(( … ))`. `bin/eapi.sh` defines ~60 predicate
functions this way (`___eapi_has_pkg_pretend() [[ ${1-${EAPI-0}} != [0-3] ]]`)
and is sourced unconditionally by `isolated-functions.sh`, so this one
construct blocked brush from parsing essentially any real ebuild/eclass.

**MERGED upstream** as
[reubeno/brush#1274](https://github.com/reubeno/brush/pull/1274) (merge
commit `18851e7`, 2026-08-20) — an ancestor of the current pin. Nothing
to carry.

### 2. Pipeline function-stage deadlock

A shell function used as a *non-last* pipeline stage ran inline in brush
rather than as a concurrent task, so once it wrote more than the OS pipe
buffer (~64 KiB) to stdout before returning it deadlocked on that write
— the next stage that would drain the pipe was never spawned. Found
live-testing real `app-arch/xz-utils` / `sys-fs/fuse` once the `multilib`
eclass family was in scope.

Still **OPEN upstream** as
[reubeno/brush#1276](https://github.com/reubeno/brush/pull/1276) (no
review yet) — a real brush bug regardless. **Not load-bearing here**:
`brush strategy #2` (2026-09-01) rewrote the three places portage's own
`bin/*.sh` hit the construct — `__save_ebuild_env |
__filter_readonly_variables [| bzip2]` in `phase-functions.sh` — so the
new `__save_and_filter_ebuild_env` helper stages the two functions
through a `${T}` temp file and neither is ever a pipeline stage. The
change lives in the **vendored** `bin/phase-functions.sh`
(`ebuild_phases::bin_dir()` overlays `bin/` over the checkout's
`bin/`; the upstream file stays pristine — see
`3rdparty/repos.toml`'s `vendored_paths`). See
[`what-this-proves.md`](../LLM/what-this-proves.md)'s "brush strategy #2" section.

**Guard**: `ebuild_phases::tests::install_does_not_deadlock_on_an_eclass_
scope_larger_than_the_pipe_buffer` (`portuale`), driven by the
`bigeclasspkg` fixture (~400 functions, ~80 KB saved environment). It
completes in ~1 s against a brush without the #1276 patch; it *hangs the
120 s deadline* if `bin/phase-functions.sh` is reverted to the
pipe form.

A real ebuild/eclass in the wild could still pipe a `pkg_*` function into
something — that path would still want #1276 upstream (or its own
strategy-#2 rewrite). Strategy #2 closed the portage-tree side only.

## Re-pin checklist (periodic — upstream `main` moves fast)

1. In `3rdparty/brush` (`origin` = `vivo75/brush`, `upstream` =
   `reubeno/brush`): `git fetch upstream`, merge a recent
   `upstream/main` into the thin fork's `main` (the staged fixes stay on
   top), push `origin main`; update the `rev` in `portuale/Cargo.toml`
   (both `brush-core` and `brush-builtins`) to the merge commit. (Once
   the staged PRs have landed, pin a plain `reubeno/brush` `main` commit
   instead and drop the fork.)
2. `cargo update -p brush-core --precise <rev>` (or just `cargo build`
   and let it re-resolve), commit the `Cargo.lock` change.
3. Verify:
   - `cargo fmt --check`, `cargo clippy --release` (zero warnings);
   - `cargo test --release -p portuale` green — the deadlock guard above
     is the one that matters, plus every real end-to-end phase test;
   - optionally `cargo test -p brush-shell --test brush-compat-tests` in
     the brush checkout of the new rev (brush's own ~2,174-case
     bash-compat suite).
4. If a newer `main` turns out to have a regression that blocks a real
   phase run: bisect it, report upstream, and pin to the last-good
   `main` commit (still upstream, still a plain rev pin) until it's
   fixed. Only re-introduce a fork if upstream won't take the fix and
   it's genuinely blocking.

## Open brush bugs found in real-world testing

### `declare -f` mangles a function with a redirected here-document

**Found 2026-09-01** running `emerge -v app-portage/eix` against a real
Gentoo tree. brush's `declare -f` (function serializer) corrupts any
function body containing `cmd <<-EOF > file`:

```bash
f() { cat <<-EOF > "${base}.c"
	#include <omp.h>
	EOF
}
```

bash's `declare -f f` round-trips this exactly. brush emits the redirect
**after** the heredoc body as `> base "${}.c"` — the `${base}` parameter
name dropped entirely — and re-indents the `<<-` body/terminator with
spaces, so `EOF` no longer terminates the heredoc.

**Impact:** `__save_ebuild_env` runs `declare -f` on every in-scope
function between phases. `toolchain-funcs.eclass`'s `_tc-has-openmp`
(and others) trips this → the written `${T}/environment` is unparseable
→ the next phase's `source "${T}/environment" || die` aborts. Breaks a
Portage's `emerge <atom>` for essentially every compiled package.

**Response (2026-09-01):** the phase-execution default flipped from the
embedded `brush` backend to a real `bash` subprocess (`ShellBackend::
Bash`; `brush` stays available via `--shell brush`). See
[`what-this-proves.md`](../LLM/what-this-proves.md), "`--shell` default is now
`bash`".

**Root-caused + fixed 2026-09-05** against `reubeno/brush` `main`
(`a250b84e`) — really *four* bugs there, later **five** per-bug branches
after the 2026-09-14 Track-B pass. Each was one commit on its own branch
in the `3rdparty/brush` checkout, staged for upstream submission
(`git format-patch` exports + write-ups in [`brush-pr/`](brush-pr/),
**three PRs still not opened**; the branches are rebased onto upstream
`6a688f19` on 2026-11-15):
`fix/declare-f-heredoc-serialization` (`f3bf115c`),
`fix/dot-parse-error-status` (`07a3723a`) and
`fix/brace-expansion-ifs-independent` (`868ff957`, test-only). The
tokenizer fix (#1416) and the pipeline-stage fix (#1276) landed upstream
and are no longer carried; their old branch tips (`bc99e6c1`,
`962051c9`) need no PR. The carried fixes are **in the pin** (first in
`vivo75/brush@5af3f6c1` / portuale `8184c11`; carried forward into every
later pin, see "Current pin" above).

1. **tokenizer** — a `${…}` / `$(…)` / `$((…))` on a here-tag line has its
   sub-tokens stolen by the pending here-doc, so `"${base}.c"` tokenizes as
   `base` + `"${}.c"` (and `<<${VAR}`'s tag becomes `VAR`). An *execution*
   bug, not just serialization. **MERGED upstream** as
   [#1416](https://github.com/reubeno/brush/pull/1416) (`7dc43800`); the
   regression snapshots stay in the fork's parser tests.
2. **AST `Display`** — the here-doc body is emitted inline (indented by the
   enclosing block, and before any later redirect on the same command)
   instead of deferred to column 0 after the line. Plus: multi-line words
   (`local x='…\n…'`) get re-indented every round-trip; `>(list)` renders
   with doubled parens; `|` / `>&` spacing. **Found 2026-09-14 (B1):** the
   deferred terminator was the *raw* tag word, quotes included
   (`<<'EOF'` → a terminator line `'EOF'`), and the command-line tag was
   not re-quoted the way a shell prints it (`<<"EOF"` / `<<\EOF` stay as
   written); both fixed in the same commit, with compat cases per quoting
   form.
3. **command exec** — a function used as a non-last pipeline stage runs
   inline to completion before the next stage is spawned → deadlocks past
   one pipe buffer. **MERGED upstream** as
   [#1276](https://github.com/reubeno/brush/pull/1276) (`144f2938`).
4. **`source` status** — a parse error inside a *sourced* file was marked
   fatal, so the `ExecutionResult` asked for `ExitShell` and the whole
   calling script stopped there (an embedded caller saw exit code 2 and no
   further execution). bash's `source`/`.` returns 2 and execution
   continues, so real `source "${T}/environment" || die` fires; brush now
   clears the fatal parse error's control flow at the `source` boundary
   only (a top-level/`-c` parse error stays fatal, and so does a POSIX
   shell; `eval` is still a known separate divergence).
5. **brace expansion vs IFS** — brace expansion built one space-joined
   string and relied on field splitting to separate its alternatives, so
   under `IFS=`/`IFS=:` (e.g. after `local IFS`) `{A..C}` stayed a single
   word. Portage's `__filter_readonly_variables` builds bash's special-variable
   list with `printf '${!%s*} ' {A..Z} {a..z} _` *after* `local IFS`, so
   the list came back malformed and nothing was filtered — `BASHOPTS`,
   `EUID`, `PPID`, `SHELLOPTS`, `UID` were saved into `${T}/environment`
   and every later `source` printed `cannot mutate readonly variable`.
   `basic_expand` now expands each alternative separately, giving each its
   own field(s), IFS-independent as in bash (this also fixed the known
   failure `echo ~/{a,b}`).

Verified on the 2026-09-14 pin: brush's own `brush-compat-tests`
0 unexpected failures (one previously-known failure now passes and was
unmarked); the ad-hoc sweep over all 211 Gentoo eclasses round-trips 2054
functions + 5 synthetic quoted-tag functions with 0 parse-fail /
0 eval-fail / 0 non-idempotent (upstream `main` baseline: 20 round-trip
failures among 1407 functions, 41 eclasses never parsed); `cargo test
--release -p portuale` green against the new pin (incl. the
`install_does_not_deadlock…` guard and the new B2/B3 regressions).

**Still to do:** open the three upstream PRs (02, 04 and 05's regression
test; 01, 03 and 06's `export` half already landed as #1416, #1276 and
#1564); once merged, re-pin to `reubeno/brush` directly (dropping the
thin fork) and reconsider flipping the `--shell` default back to `brush`
— which also waits on #94's remaining `declare`/`local` half upstream
([#1280](https://github.com/reubeno/brush/pull/1280), open, still a
Draft; the fork carries the small builtin-local fix 06 meanwhile).

### Declaration builtins never assignment-expand an expanded name

**Found 2026-09-20, staged 2026-09-23 as fix 06 (backlog #94).**
`var=CC; prog=( gcc ); export ${var}="${prog[*]}"` left `CC` empty
(exit 0) on the pin and on upstream `main` alike — the parser only
recognises a literal assignment name, so the operand reached the
builtin as `CommandArg::String` and `export` silently marked nothing.
`declare`/`local`/`readonly`/`typeset` rejected it instead
(`not a valid variable name`). bash assigns after expansion (POSIX XCU
2.9.1). Impact: `toolchain-funcs.eclass` `_tc-getPROG` sets the
compiler vars exactly this way, so `tc-getCC` echoed empty and every
`tc-check-openmp` consumer died in `pkg_pretend` under `--shell brush`.
Fix: re-examine the expanded string inside the builtins (split on the
first `=`, honour `+=`, route valid scalar names through the existing
assignment path) — deliberately not upstream
[#1280](https://github.com/reubeno/brush/pull/1280)'s shape (still a
Draft with breaking changes). **`export`'s half landed upstream 2026-11**
as [#1564](https://github.com/reubeno/brush/pull/1564) (`e59919d5`, with
the name check); the `declare`/`local`/`readonly`/`typeset` half stays
on the fork's `main` (the `brush-builtins/src/declaration.rs` module,
`fix/declaration-assignment-expansion`). Write-up + patch in
[`brush-pr/06-declaration-assignment-expansion.md`](brush-pr/06-declaration-assignment-expansion.md).
Removes one of the two blockers to revisiting the `--shell` default (the
other is #5, now three unopened PRs).

## What is *not* tracked here

This was targeted spike-and-fix work, not an exhaustive brush ↔ bash
compat sweep. Real ebuilds/eclasses almost certainly exercise brush
incompatibilities not yet tried. New ones are their own slices — fix
upstream first, or (for portage-tree `bin/*.sh`) rewrite the offending
construct, `brush strategy #2` style — and get recorded here.

- **2026-09-13 — a compiled ebuild's `src_compile` no-ops under brush
  (#38 G3 smoke). FIXED 2026-09-14 (B1–B4).** `TEST/images/overlay/porttest/
  porttest/splitdebug` (a `src_compile` whose heredoc pattern is
  `cat > pt-sd.c <<-'EOF'` plus `tc-getCC`) under `emerge --shell brush
  --buildpkgonly` — or `ebuild --shell brush <fixture> install` — returned
  0 but produced an **empty image**: `work/` stayed empty, so `src_install`
  had nothing to `dobin`, alongside `error: declare: cannot mutate readonly
  variable` and `env: '': No such file or directory` noise. Root causes:
  the quoted-tag terminator defect in fix 02 (B1), the silent
  `source`-abort (B2) and the missing `$BASH` + IFS-dependent brace
  expansion (B3). Re-run on the 2026-09-14 pin: `emerge --shell brush
  --buildpkgonly porttest/splitdebug` exits 0 and the archive's
  `image.tar.zst` carries `usr/bin/pt-splitdebug`, `usr/lib64/libptsd.so*`
  and the splitdebug `.debug`/`.build-id` trees (12 KiB installed tree, not
  the old 1 KiB empty image); the same shape is pinned fixture-side by
  `dev-libs/heredocpkg` (Bash/Brush image-set equality test) and by the
  corrupt-saved-environment regression test. See `TEST/findings/l2.md`
  "#38 S2" and `LLM/what-this-proves.md`'s Track-B slice note.

- **2026-09-20 — declaration builtins never assignment-expand an expanded
  name (`export ${var}=value`). STAGED as fix 06 2026-09-23 (backlog #94,
  moved to the tracked set above).** 2026-11-15: `export`'s half landed
  upstream as [#1564](https://github.com/reubeno/brush/pull/1564); the
  `declare`/`local`/`readonly`/`typeset` half stays on the fork.
  Upstream's open, breaking
  [#1280](https://github.com/reubeno/brush/pull/1280) remains the
  long-term fix path and is deliberately not carried in the fork; the
  fork carries the small builtin-local fix instead. Detail:
  [`brush-pr/06-declaration-assignment-expansion.md`](brush-pr/06-declaration-assignment-expansion.md).
  The mechanism paragraph below is kept as the derivation trail.
  `var=CC; prog=( gcc ); export ${var}="${prog[*]}"` leaves `CC` empty (exit 0)
  instead of `gcc`, on the old pin (`b9524ad5`) and on upstream
  `reubeno/brush` main (`6bada559`, built and run 2026-09-20) alike —
  and still on the current pin (`4edb1f43`), which is the same upstream
  base. Upstream's open, breaking
  [#1280](https://github.com/reubeno/brush/pull/1280) ("fix(core)!:
  centralize assignment expansion + overhaul declaration builtins") is
  the fix path; it is deliberately not carried in the fork. brush's
  parser only
  recognizes a syntactically literal assignment name
  (`brush-parser/src/word.rs:1263`), so the word reaches the builtin as
  `CommandArg::String`; `export`'s `String` branch
  (`brush-builtins/src/export.rs:72-95`) only marks an existing variable
  exported (silent no-op) and `declare`/`local` reject it with `not a
  valid variable name` (`declare.rs:299`). bash assigns after expansion
  for declaration builtins (POSIX XCU 2.9.1). Impact: real
  `toolchain-funcs.eclass` `_tc-getPROG` (`:25-45`) sets the compiler
  vars this way whenever `CC`/… is unset, so under `--shell brush`
  `tc-getCC` echoes empty and every   `tc-check-openmp` consumer dies in
  `pkg_pretend` (live: `emerge --shell brush media-gfx/gimp` —
  `Your current compiler does not support OpenMP!` plus two
  `command not found: -E` from the failure diagnostics). Done as fix 06
  (split on the first `=` in the declaration builtins) with the compat
  case, and the pin guard is Phase 6 S4. A second, independent blocker to
  revisiting the `--shell` default.

## References

- [`reubeno/brush`](https://github.com/reubeno/brush) — the embedded
  bash interpreter.
- [`shellgei/rusty_bash`](https://github.com/shellgei/rusty_bash) — an
  alternative Rust bash implementation, evaluated as a backend candidate
  (see [`agent-context.md`](../LLM/agent-context.md), "The bash-execution backend").
