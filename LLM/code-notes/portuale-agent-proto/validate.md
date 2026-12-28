# crates/portuale-agent-proto/src/validate.rs
The closed allowlist applied to an agent job's `emerge` and `mrg` argv.

## module
- Purpose: an admitted peer may ask the agent to run a command as root, so this module accepts only the options a job class needs, only the positional kind it may carry, and only a program from the agent's own bin directory (the program check lives in `portuale-agent/src/auth.rs`).
- Policy source: ponte `docs/architecture.md` §2.1 and the owner decision of 2026-12-04 (a closed set per class, written here; `-g`/`--getbinpkg` and `-G`/`--getbinpkgonly` admitted in `Update` on 2026-12-04). Portage 3.0.83 `lib/_emerge/main.py` is cited only for the shape of an option (`options` :18, `actions` :299, `argument_options` :325, `insert_optional_args` :99/145, `parse_opts` :295).
- The parser used here is `parse_recognized`, not `parse`: the validator must see options portuale itself does not implement (`--accept-properties`, `--select`, `--autounmask-write`) so it can tell "known but not allowed for this job" from "unknown option". `parse` still rejects `implemented: false` rows, so portuale's output does not move.
- `JobClass` comes only from the action options the agent itself supplied (tokens whose index is not in `user_extra`); no action means `Update`. An action word in `user_extra` is refused as `changes the command`, so a client cannot switch the command with text meant as an atom or a value. Two actions in the agent's own tokens: the first selects the class, the second is refused by the class table.
- `Select`/`Deselect` with the value `n` do not select their class (`--select=n` is the inverse of `--oneshot`, not a command); they fall through to `Update`, where `--select`/`--deselect` are not accepted, so such a request is refused instead of silently ignored.
- Always refused, whatever the class, with their own reason: `--ask`/`-a`, `--color`, `--ignore-default-opts` (`set by the agent`); `--root`, `--config-root`, `--sysroot`, `--prefix` (`moves the target system`); `--jobs` outside 1-16 or without a value, `--backtrack` above 100 (`above the agent's maximum`); `--autounmask` other than bare or `n`. The first `--jobs`/`--backtrack` cases are keyed on the long name, so short, inline, separate and bundled spellings all reach the same refusal at the option or value word.
- Values are consumed by the same rules `emerge` uses, so a user word that becomes a value is judged as a value, never as an option: `--exclude --root=/x atom` is a legal exclude value, while a bare `--root=/x` is refused. This is why the validator parses with the shared table instead of matching words itself.
- Positionals are layered fail-closed: `NAME=value` with an uppercase name (`environment assignment`), an absolute/relative path or an `.ebuild`/`.tbz2`/`.xpak`/`.gpkg.tar` suffix (`path argument not allowed`), then the class kind (atom for `Unmerge`/sestante, atom or `@set` for `Update`/`Depclean`/`Select`/`Deselect`, repository name for `Sync`). Lowercase `foo=bar` and metacharacters fall to `portage-dep`'s atom parser and are refused there; nothing is shell-expanded.
- `InvalidArg.index` is the index into the words after the program; the agent shifts it back to the request's `argv` position and clamps it to the last word for refusals with no word of their own (a missing `--pretend`).
- Sestante has no bundles: `revdep-rebuild` accepts only `-p`/`--pretend` and `-h`/`--help` and needs `--pretend` unless help, and every word is scanned before the help short-circuit, so `-h --root=/x` cannot hide a refused tail. `qcheck` takes its exact read-only option table and atoms.
- A sestante word the user typed (`user_extra`) is judged by the same table as an agent word, then refused as `changes the command` only when `sestante_changes_command(applet, long)` says the option changes which command runs. This mirrors `emerge`'s typed action options, but per applet: only the `euse` modes answer `true`; every other row is `false`; it is the single place a future applet or option must decide, and `sestante_changes_command_is_only_the_euse_modes` pins today's answer. An untyped word never reaches the predicate, so a request without `user_extra` keeps every accepted form it had.
- `--select` is modelled as an optional `y`/`n` value, as Portage does (`insert_optional_args`, `default_arg_opts`), not as a plain value: otherwise `--select --root=/x` would be read as `--select` with the value `--root=/x` here while `emerge` reads `--root` as an option. The row stays `implemented: false`; portuale's `parse` still reports it as not implemented, and the golden table does not move.

## fn rule_name / rule_options
- `RULES` names every rule an allowlist file may keep, one per class the validator returns: the six `emerge` classes plus the two sestante applets. `rule_name` maps a `JobClass` to that name; `Sestante(applet)` maps to the applet, which is exactly the rule name. `rule_options` is the one options table the file loader reads: `ALLOWED` for an `emerge` class, `QCHECK_OPTIONS`'s longs and the `REVDEP_REBUILD_OPTIONS` longs. A new class or applet option therefore widens the validator and the file grammar in one edit; there is no second list to drift.
- `ValidatedOption` and `Validated::options` carry the shared table's long spelling and the index in the words after the program for every option word the request used, in argv order (a bundle is several entries at one index). A class's own action option (`class_actions`: `--unmerge`/`--rage-clean`, `--depclean`/`--prune`, `--sync`, `--select`, `--deselect`) is not an entry: it names the class, not an extra permission. `validate_emerge`, `validate_revdep_rebuild` and `validate_qcheck` all fill it, so a narrowing reader sees the same words for every applet.
- Impact on ponte (read only): `grep -rn "Validated" ../ponte/src` finds nothing, so ponte neither builds a `Validated` literal nor destructures it without `..`; the additive field needs no ponte follow-up.

## fn validate_argv
- Entry point for `emerge` and the two sestante applets. An unknown applet is `program not allowed` at index 0. The first refusal wins, in token order.

## fn refuse_parse_error
- A tokenizer error is mapped to the reason the user needs: a known long or short is `not allowed for this job` (or `above the agent's maximum` for `--jobs`/`--backtrack`, or the specific always-refused reason), an unknown word is `unknown option`; a missing value keeps the option's always-refused reason when it has one.

## fn validate_sestante
- Entry for the two applets: builds `JobClass::Sestante(applet)` and hands `user_extra` plus the `sestante_changes_command` predicate to `validate_sestante_with`. A typed option must first be a row of the applet's table, so an unknown typed word is `not allowed for this job` exactly as an untyped one; only a row whose option changes the command gets `changes the command`. `revdep-rebuild` still needs `--pretend` unless `-h`/`--help`, and the whole argv is scanned before that short-circuit.

## fn sestante_changes_command
- Every row of `REVDEP_REBUILD_OPTIONS` (`--pretend`, `--help`, `--json`) and `QCHECK_OPTIONS` answers `false`; only the four `euse` modes answer `true`. A new applet or option must decide here; changing the answer breaks `sestante_changes_command_is_only_the_euse_modes`, so the widening is visible. `validate_sestante_with` takes the predicate as a parameter, which lets `sestante_typed_option_that_changes_the_command_is_refused` inject one that returns true and exercise the refusal branch without adding a row to a live table.

## Tests
- One test per rule in `src/tests/validate.rs`, named after the refusal it pins; `every_allowed_name_exists_in_the_shared_table` keeps the policy table honest, and `every_allowlist_example_is_accepted` runs the forms ponte copies. The red evidence was the whole suite against `unimplemented!()` stubs (24 failures, one pass because the example list was empty).
- `src/tests/validate.rs` also pins the sestante typed-option decision: `sestante_typed_option_is_accepted` and `sestante_typed_unknown_option_is_refused` are guards (today `user_extra` was dropped, so they already held; they stop a later change from narrowing what a typed word may be), `sestante_changes_command_is_only_the_euse_modes` is the red that fails to build until the helper exists, and `sestante_typed_option_that_changes_the_command_is_refused` is the injected-predicate unit test of the refusal branch.
- `src/tests/allowlist_pins.rs` pins the owner's decision itself. `select_list_is_exactly_pretend_verbose_quiet` fixes both world classes at `--pretend`/`--verbose`/`--quiet` and shows every other `Update` name, plus `--ask`, is refused at the word after the action. `qcheck_options_are_the_pinned_set` fixes the 13 `QCHECK_OPTIONS` triples, accepts all 26 spellings (with a value word after `-F`/`-s`) and refuses `-x` and `-qv`. `revdep_rebuild_without_pretend_is_refused` pins the `needs --pretend` refusal, the `-v` refusal and the `-p -x` index. The qcheck test reads `QCHECK_OPTIONS` and `SestanteOption` through `pub(crate)`; they stay out of the public API. Deliberate red proofs (not kept) added `--ask` to the `Select` row and a fake `-x` option, and the matching test failed each time.

## JobClass::Mrg / validate_mrg (#1022)
- Decision: `mrg` is a unit `JobClass::Mrg` variant with its own exact table, borrowing pieces of both model classes (the fixed-class shape of sestante, the per-kind value checks of `emerge`). Three exhaustive matches extended, compiler-enforced: `rule_name` gains `Mrg => "mrg"`; `class_actions` shares the `&[]` arm with `Update`/`Sestante` (no admitted action exists); `check_positional` shares the atom-or-set arm with `Update`. `validate_argv` gains the `"mrg" => validate_mrg(args, user_extra)` arm.
- Dedicated `MRG_OPTIONS` table: 22 rows, `--getbinpkgonly` first, then the 21 `remote_*` longs in `mrg.rs::OPTIONS` order (`crates/portuale/src/mrg.rs:889-1102`: all `short: None`, `Kind::Value` except the `--remote-require-ledger-match` flag; `--getbinpkgonly` is `Kind::Flag` at `mrg.rs:491-499`). Deliberately NOT in `ALLOWED`: `every_allowed_name_exists_in_the_shared_table` requires every `ALLOWED` name to be a row of the shared emerge table, which has no remote words. The allowlist file sees the class only through `rule_options("mrg")`; `RULES` gains `"mrg"`.
- Value kinds mirror the runtime validator `remote::check_remote` (`crates/portuale/src/remote/mod.rs:292-405`): host name (non-empty, no `@` per `mod.rs:301-306`, plus shell-syntax and leading-`-` refusal); port as `u16` 1-65535 (`mod.rs:307-312`); absolute path for `--remote-portuale-dir` (`mod.rs:366-370`), and for `--remote-key-file`, `--remote-portuale-binary` and `--remote-workdir` by the entry's stricter rule (the runtime leaves those loose); placements parsed like `ConfigPlacement::parse` (`mod.rs:120-132`) for `--remote-etc-portage`/`--remote-vdb`, server-only for `--remote-edb`; choices for `--remote-strict-host-key-checking` and `--remote-transport`; `u64` for `--remote-timeout`/`--remote-max-clock-skew`; `--remote-ssh-args` as one free-text value with no per-token check; loose non-empty values for `--remote-root`, `--remote-binpkg`, `--remote-config-protect(-mask)` and `--remote-ledger-dir`, mirroring the runtime's looser check there.
- `--getbinpkgonly` is REQUIRED: a job without it is refused with `needs --getbinpkgonly`, mirroring the `validate_revdep_rebuild` `--pretend` gate shape (the remote run enforces it anyway at `remote/plan.rs:67-70`).
- User-typed words that change the command are refused as `changes the command` by a pre-table `MRG_CHANGES_COMMAND` set (`--remote-hostname`, `--remote-transport`, `--remote-binpkg`, `--vdb-backend`, `--vdb-path`, `--future-options`). Pre-table matters: the last three are not admitted at all, so the check must run before the table lookup. A typed `--remote-user` (or any non-command word) rides along and validates identically to the untyped form.
- Any other remote option without `--remote-hostname` is refused with `needs --remote-hostname`, mirroring the runtime's `REMOTE_OPTION_IDS` usage error (`mod.rs:252-275`, `293-298`).
- `auth.rs::split_program` admits `<bin>/mrg` (1 word) and `<bin>/portuale mrg` (2 words), resolved from `bin_dir` like the other applets.
- `allowlist_file.rs` needed no change: the single-word rule name `mrg` flows through the existing `split_rule`/`keeps_option` path via `RULES` and `rule_options`.
- Docs: `docs/portuale-agent-network.md` gained the "Threat model of the `mrg` class" section (the three risky options in plain sentences) and `mrg` in the rule-names list.

## validate_mrg (listing exception)
- `--remote-list-installed` is the last `MRG_OPTIONS` row (a flag) and joins `MRG_CHANGES_COMMAND` (it changes what runs: read vs install). The `--getbinpkgonly` gate is skipped when the flag is present (required for installs, unnecessary for a read, accepted alongside it); the `--remote-hostname` gate still applies through the `other_remote` arm. Positionals, `--remote-binpkg` and shared-table `Kind::Action` words are refused with combination-naming reasons, order-independent via a pre-scan (a `--remote-binpkg` before the flag is the same combination as one after it).

## DISPATCH_CONF_OPTIONS / ETC_UPDATE_OPTIONS / validate_config_update (#1016)
- Decision: config updates are a job class (`JobClass::Sestante("dispatch-conf" | "etc-update")`), with closed option tables, pinnable and removable by the allowlist file (`RULES` gained both rows). Rejected: keeping them out of the agent (the refusal captured in `LLM/evidence/02.995/probe.md` is the gap; `qcheck` already runs as a root job and these are its peer applets).
- No positional word (the applets scan the whole protected tree; a client-supplied directory list is a widening for another day). `--answers` stays: it is the deterministic driver. `--automode` takes `-3`, `-5` or `-7` only (`-9` asks for confirmation, which sestante never does, and the applet refuses it too). Values are the next word; the `=` spelling is not in the table. Options without a short spelling use `""`, which never matches a word.
- Interactive menus start an editor as root (`dispatch-conf` `e`, and `sdiff`'s own editor keys during `m`), which is a root shell. The owner chose (2026-12-06) to gate both rows on `--allow-root-shell`: `AllowlistValidator::validate` refuses them without it (`needs --allow-root-shell`), and `is_root_shell` counts them so the start writes the audit line. An earlier version forced `EDITOR`/`VISUAL` to `/bin/false` in the runner instead; that code is gone.
- Symlinked updates (e.g. `/etc/ssl/certs/*.pem`) are skipped by the applets today (#1017), so a job skips them too.

## validate_mrg (remote preview, #1119) and REVDEP_REBUILD_OPTIONS `--json` (#1123)
- `--pretend` is the second `MRG_OPTIONS` row, long spelling only (no `mrg` row has a short form). It counts as a remote word, so it needs `--remote-hostname`: a local `mrg --pretend` would still apply global updates. A pre-scan (`mrg_has_option`) refuses it with `--remote-list-installed` and `--remote-binpkg`, in either order. It is not in `MRG_CHANGES_COMMAND`: a typed `--pretend` only makes the job do less.
- `--json` for `revdep-rebuild` has no short form (`short: ""` matches no word). It does not count as `--pretend`. The sestante applet takes it through the shared `--json` split (`sestante/src/common.rs`). Owner decision 2026-12-22: no run without `-p`.

## validate_mrg `--keep-going` (#1128)
- Third `MRG_OPTIONS` row, long spelling only. The remote plan honours it (`remote/plan.rs`, `run_remote_plan`): a failed unit drops its dependents and the rest merge; pinned by `pmtest` `test_mrg_remote_keep_going_*`. Like every word but `--getbinpkgonly` it needs `--remote-hostname`. A missing binary for a row (`NoVisibleCandidate`) still aborts.

- The writing applets (`euse`, `eix-update`, `eclean-pkg`, `eclean-dist`) live in the `write_applets` submodule (see its note). `sestante_changes_command` is now true for the four `euse` modes.

## fn validate_profile (validate/write_applets.rs)
The `profile` row (#1120): action words, no options. `--brief` is not admitted.

## `--remote-edb` admitted again (#1155)
Commit `362b4d71` had left it out because the server writes its index cache there. Owner decision 2026-12-23:
the removal added no safety, since `--remote-ssh-args` (any command) and `--remote-ledger-dir` (a server
write) are admitted.

## validate_mrg without `--remote-hostname` (#1130)
`mrg --getbinpkgonly ATOM` alone is accepted and installs on the server. Owner decision 2026-12-23: keep it.

## writing applets: `-flag`, upper case, `--json`, `eclean` words (#1142)
- `args::parse` splits any `-xyz` word into short options, so `-nls` cannot be a flag before `--`; `-ipv6`
  would be `-i -p v6`. After `--`, `args::parse`, `common::split` and `host::strip` all take every word as a
  positional, so the table admits `--` (only for `euse`) and then only `[-]FLAG` words. Ponte has to send `--`.
- `--json` is taken by `common::split` wherever it stands before `--`.
- `eclean-dist -i` is not admitted although parsed: the applet refuses it (never prompts). `-i` is
  `eclean-pkg`'s `--ignore-failure`.

## validate_mrg: update options and removals (#1168, #1167)

- `parse_mrg_short` (was `parse_mrg_update`; `-1`/`--oneshot` joined the set in #1170) reads a short word or a `--deep` spelling with `portage_emerge_args::parse_recognized`, the emerge table. Every option in the word must be `--update`, `--deep`, `--newuse` or `--oneshot` (`MRG_SHORT_OPTIONS`), and a `--deep` value a number; otherwise the word falls through to the exact-long rows and is refused. `-D2` is not a row of that table and stays refused, as for the `emerge` classes. They count as `other_remote`, so they still need `--remote-hostname`.
- `--unmerge` / `--depclean` (owner, 2026-12-23; ponte): a hostname is required as an option of its own (a host spelled inside another option's value does not count), so an agent job cannot remove packages from the server through `mrg`. Atoms only (`JobClass::Unmerge` positional check refuses sets). `--keep-going` is refused: a remote removal stops at the first failure. The validated class is `JobClass::Unmerge` / `JobClass::Depclean`, so an allowlist file that drops `emerge unmerge`/`emerge depclean` also stops `mrg --unmerge`/`--depclean`.

## static MRG_OPTIONS (`--oneshot`, #1170)
- A remote install records in the client's world, so ponte must be able to ask for a one-shot install. `--oneshot` is refused with `--unmerge` and `--depclean` (`MRG_NOT_WITH_REMOVAL`). `mrg` itself had no `--oneshot` row before #1170.

## listings (#1169)
- `--remote-list-ledger` is admitted like `--remote-list-installed` and, unlike it, also refuses the update options and `--oneshot`. `MRG_OPTIONS` now has 23 `--remote-*` rows.
