# Research — #1022, the agent admits an `mrg` job class (S0)

Read-only investigation, branch `backlog/1022-1028-ponte`, both repositories clean.

State check (both repos, no changes made):

```
$ git -C /home/vivo/repo/PORTUALE/portuale status --short --branch
## backlog/1022-1028-ponte
$ git -C /home/vivo/repo/PORTUALE/pmtest status --short --branch
## backlog/1022-1028-ponte
$ git -C /home/vivo/repo/PORTUALE/portuale rev-parse --short HEAD
1b2a1fbe
```

> Note on line numbers: the runbook's numbers come from `d711ec83`; the branch has advanced three items to `1b2a1fbe` (items #1023, #1028, #1024 are in). Every `file:line` below is from the **current** tree (`1b2a1fbe`), re-derived by symbol name, not copied from the brief.

---

## 1. How an existing class is wired end to end

Two model classes: `emerge` (the shared-parser class) and a sestante applet (exact table). A new `mrg` class needs pieces of both.

**`emerge` — `validate_emerge`** (`crates/portuale-agent-proto/src/validate.rs:233-278`):

1. `parse_recognized(args)` tokenises (`:234`), `refuse_parse_error` maps tokeniser errors to reasons (`:236`, `:440-456`).
2. `detect_class(&tokens, user_extra)` reads the class from the agent's own action tokens (`:238`, `:281-304`).
3. Per token: positional → `check_positional` (`:243-246`); option → `user_extra` command-change refusal (`:253-255`) then `check_option` (`:256-263`); options are collected unless they are the class's own actions (`:264-269`).

**sestante — `validate_sestante_with`** (`validate.rs:724-760`) dispatches per applet to `validate_revdep_rebuild` (`:763-812`), `validate_config_update` (`:823-864`), `validate_qcheck` (`:867-911`). It takes an injected `changes_command` predicate (`:728`, `:716-718`) so a unit test can exercise the refusal branch without a table row. The exact option tables are `SestanteOption` slices (`:540-544`, `:547-701`) matched by exact `short`/`long` string.

**Functions to mirror for a new `mrg` class:**

| Concern | Existing anchor | What `mrg` needs |
|---|---|---|
| Validator entry | `validate_argv` `validate.rs:213-230` | new arm `"mrg" => validate_mrg(args, user_extra)` |
| Class enum | `JobClass` `validate.rs:15-31` | new unit variant `Mrg` |
| Rule name | `rule_name` `validate.rs:150-160` (exhaustive match) | `JobClass::Mrg => "mrg"` |
| Rule list | `RULES` `validate.rs:136-147` | add `"mrg"` |
| Rule options | `rule_options` `validate.rs:163-184` | `"mrg" => MRG_OPTIONS...` (for the allowlist file) |
| Option table | `ALLOWED` `validate.rs:57-113` / `SestanteOption` `:540-544` | a dedicated `MRG_OPTIONS` table (see below) |
| Option checks | `check_option` `validate.rs:355-407` | mirror reasons `REASON_SET_BY_AGENT` `:186`, `REASON_MOVES_TARGET` `:187`, `REASON_NOT_ALLOWED` `:189`, `REASON_MISSING_VALUE` `:197`; add per-kind value checks |
| Required option | `validate_revdep_rebuild` `--pretend` gate `validate.rs:797-806` | same shape for `--getbinpkgonly` |
| Positionals | `check_positional` `validate.rs:410-437` (exhaustive match) | `JobClass::Mrg` arm (atoms/sets, like `Update`, `:425-427`) |
| Class actions | `class_actions` `validate.rs:327-336` (exhaustive match) | `JobClass::Mrg => &[]` or the mrg action set |
| `user_extra` | `validate_emerge` `:253-255`, `detect_class` skip `:290-292`; index shift `auth.rs:250-258` | same rule (see §4) |
| Program split | `split_program` `auth.rs:307-345` | `mrg` / `portuale mrg` (see §5) |
| Tests | `tests/validate.rs` helpers `accepts`/`refuses` `:17-24`; `tests/allowlist_pins.rs` pinned-set style `:62-108` | one refusal per kind + a pinned-set test |

**Critical design constraint on `parse_recognized`.** `validate_emerge` starts with `parse_recognized` (`validate.rs:234`), which uses the *emerge* option table (`crates/portage-emerge-args/src/lib.rs:163-165`). That table contains **no** `--remote-*`, `--vdb-backend`, `--vdb-path` or `--future-options`:

```
$ grep -rn 'vdb-backend\|vdb-path\|future-options\|remote-hostname' crates/portage-emerge-args/src/
(no output)
```

So the mrg validator cannot simply feed the mrg argv to `parse_recognized`: it would return `ParseError::Unknown` for every `--remote-*`. The mrg class needs its **own table** covering the mrg surface (a `SestanteOption`-style table with `long`, `takes_value`, `kind/choices`), grounded in `mrg.rs::OPTIONS`. `parse_recognized` can only be reused if the mrg-only words are split off first; the cleaner mirror of the existing code is a dedicated exact table, like the sestante classes.

**Do not put `remote_*` names in `ALLOWED`.** `ALLOWED` (`validate.rs:57-113`) is the emerge-table-keyed static, and an existing test asserts every name in it is a row in `portage_emerge_args::lookup_long`:

```
$ sed -n '311,334p' crates/portuale-agent-proto/src/tests/validate.rs
fn every_allowed_name_exists_in_the_shared_table() {
    for (class, names) in ALLOWED {
        for name in *names {
            assert!(portage_emerge_args::lookup_long(name).is_some(), ...);
        }
    }
    for class in [JobClass::Update, ... JobClass::Deselect] { ... }
}
```

Adding `Mrg`/`remote_*` to `ALLOWED` would break that test (and editing it is forbidden). The mrg option set must live in its own table and reach the allowlist file only through `rule_options("mrg")`.

---

## 2. The `mrg.rs` OPTIONS table: every `remote_*` option

The table is `const OPTIONS` at `crates/portuale/src/mrg.rs:74-1138`. The remote block starts at `:889` and runs to `:1102`. It contains **21** `remote_*` rows (verified two ways):

```
$ awk '... /const OPTIONS/ ...' crates/portuale/src/mrg.rs | grep -c 'id: "remote'
21
```

Extraction command and trimmed output (id | long | code Kind | choices):

```
$ awk '/const OPTIONS: &\[Opt\] = &\[/{f=1} f&&/^];/{f=0} f' crates/portuale/src/mrg.rs | awk '...'
remote_hostname | --remote-hostname | Value | choices=[]
remote_user | --remote-user | Value | choices=[]
remote_port | --remote-port | Value | choices=[]
remote_key_file | --remote-key-file | Value | choices=[]
remote_timeout | --remote-timeout | Value | choices=[]
remote_ssh_args | --remote-ssh-args | Value | choices=[]
remote_strict_host_key_checking | --remote-strict-host-key-checking | Value | choices=["accept-new", "yes", "no"]
remote_max_clock_skew | --remote-max-clock-skew | Value | choices=[]
remote_root | --remote-root | Value | choices=[]
remote_workdir | --remote-workdir | Value | choices=[]
remote_transport | --remote-transport | Value | choices=["ssh", "local"]
remote_binpkg | --remote-binpkg | Value | choices=[]
remote_config_protect | --remote-config-protect | Value | choices=[]
remote_config_protect_mask | --remote-config-protect-mask | Value | choices=[]
remote_etc_portage | --remote-etc-portage | Value | choices=[]
remote_vdb | --remote-vdb | Value | choices=[]
remote_edb | --remote-edb | Value | choices=[]
remote_ledger_dir | --remote-ledger-dir | Value | choices=[]
remote_require_ledger_match | --remote-require-ledger-match | Flag | choices=[]
remote_portuale_binary | --remote-portuale-binary | Value | choices=[]
remote_portuale_dir | --remote-portuale-dir | Value | choices=[]
```

The clap-level kind is `Kind::Value` for 20 of them and `Kind::Flag` only for `--remote-require-ledger-match` (`mrg.rs:1073-1082`, `kind: Kind::Flag`). `choices` are populated only for `--remote-strict-host-key-checking` (`mrg.rs:959`) and `--remote-transport` (`mrg.rs:999`).

### Accepted-options table (final)

Owner decision 2026-12-08: **every** `remote_*` option is admitted, each with a value check by kind. The "value kind / check" column is grounded in the existing runtime validator `remote::check_remote` (`crates/portuale/src/remote/mod.rs:292-405`), which already classifies these values.

| # | Long name | Takes value | Value kind | Admitted | Check by kind (grounding) |
|---|---|---|---|---|---|
| 1 | `--remote-hostname` | yes (`Value`) | host name | **yes** | non-empty, no `@`; remote select (mod.rs:301-306); required-by-runtime when any other remote option is present (mod.rs:293-298) |
| 2 | `--remote-user` | yes (`Value`) | SSH login user name | **yes** | non-empty, single token (mod.rs:377) |
| 3 | `--remote-port` | yes (`Value`) | TCP port 1–65535 | **yes** | `u16` parse, `> 0` (mod.rs:307-312) |
| 4 | `--remote-key-file` | yes (`Value`) | absolute path | **yes (RISKY)** | absolute path (backlog #1022); code today only non-empty (mod.rs:379) |
| 5 | `--remote-timeout` | yes (`Value`) | non-negative integer (s) | **yes** | `u64` parse (mod.rs:313-318) |
| 6 | `--remote-ssh-args` | yes (`Value`) | free text, one value, **no per-token check** | **yes (RISKY)** | pass-through, whitespace-split later (mod.rs:167, 381) |
| 7 | `--remote-strict-host-key-checking` | yes (`Value`) | choice `accept-new\|yes\|no` | **yes** | choice set (mrg.rs:959; mod.rs:327-332) |
| 8 | `--remote-max-clock-skew` | yes (`Value`) | non-negative integer (s, 0 disables) | **yes** | `u64` parse (mod.rs:319-324) |
| 9 | `--remote-root` | yes (`Value`) | absolute path (client `${ROOT}`) | **yes** | path, default `/` (mod.rs:338) |
| 10 | `--remote-workdir` | yes (`Value`) | absolute path | **yes** | absolute path (backlog); default `/var/tmp/portage-remote` (mod.rs:385-386) |
| 11 | `--remote-transport` | yes (`Value`) | choice `ssh\|local` | **yes** | choice set (mrg.rs:999; mod.rs:333-337) |
| 12 | `--remote-binpkg` | yes (`Value`) | one binpkg file path | **yes** | path (non-empty; mod.rs:388) |
| 13 | `--remote-config-protect` | yes (`Value`) | space-separated path list | **yes** | raw string today (mod.rs:357-360) |
| 14 | `--remote-config-protect-mask` | yes (`Value`) | space-separated path list | **yes** | raw string today (mod.rs:361-365) |
| 15 | `--remote-etc-portage` | yes (`Value`) | placement `server:<path>\|client:<path>` | **yes** | `ConfigPlacement::parse` (mod.rs:389-392, 123-131) |
| 16 | `--remote-vdb` | yes (`Value`) | placement `server:<path>\|client:<path>` | **yes** | `ConfigPlacement::parse` (mod.rs:339-342) |
| 17 | `--remote-edb` | yes (`Value`) | placement `server:<path>` **only** | **yes** | `ConfigPlacement::parse` then `client:` refused (mod.rs:345-356) |
| 18 | `--remote-ledger-dir` | yes (`Value`) | server directory path | **yes** | non-empty; path (mod.rs:395) |
| 19 | `--remote-require-ledger-match` | **no** (`Flag`) | flag | **yes** | `get_flag` (mod.rs:396) |
| 20 | `--remote-portuale-binary` | yes (`Value`) | absolute path | **yes (RISKY)** | absolute path (backlog); code today non-empty (mod.rs:366) |
| 21 | `--remote-portuale-dir` | yes (`Value`) | absolute path | **yes** | absolute; non-`/` refused (mod.rs:367-374) |

Plus the one non-`remote_*` option that the owner requires:

| Long name | Takes value | Value kind | Rule | Grounding |
|---|---|---|---|---|
| `--getbinpkgonly` | no (`Flag`, short `-G`) | flag | **REQUIRED** — a job without it is refused | `mrg.rs:490-499`; remote run already enforces it at `remote/plan.rs:67-70` ("remote execution requires --getbinpkgonly") |

**The three risky options, called out explicitly** (per the owner decision recorded in backlog #1022):

- `--remote-ssh-args` — one free-text value, **no per-token check**. A browser can make the server run any command through ssh (`-o ProxyCommand=...`). Must be documented as **not** validated token by token.
- `--remote-key-file` — points ssh at any key file the agent user can read.
- `--remote-portuale-binary` — ships any file the agent user can read to the client.
- Isolation of the agent is the **installer's** job; these three are admitted anyway.

**Kinds not pinned by the backlog but implied by "each with its value check by kind"** (own judgement surface — see OWNER QUESTION): `--remote-user` (user name), `--remote-timeout` / `--remote-max-clock-skew` (non-negative integers), `--remote-root` / `--remote-binpkg` / `--remote-ledger-dir` (paths), `--remote-config-protect(-mask)` (path lists), `--remote-edb` (server-only placement, stricter than etc/vdb).

---

## 3. Does `JobClass` need a `Mrg` variant? Every match that must handle it

**Yes.** There is no "mrg" class today; `validate_argv` (`validate.rs:218-229`) matches only `"emerge"` and four sestante names, and falls through to `REASON_PROGRAM` (`:224-228`). A `JobClass::Mrg` unit variant is the kind-consistent way to represent it.

`grep -rn 'JobClass::' crates/` shows `JobClass` is used **only** in `crates/portuale-agent-proto` (plus its re-export in `lib.rs:36`); neither `crates/portuale-agent` nor `crates/portuale` matches on it. The three **exhaustive** `match` blocks on `JobClass` (which will fail to compile without a `Mrg` arm — the compiler enforces coverage) are:

| file:line | item | required change |
|---|---|---|
| `crates/portuale-agent-proto/src/validate.rs:150-160` | `rule_name` | add `JobClass::Mrg => "mrg"` |
| `crates/portuale-agent-proto/src/validate.rs:327-336` | `class_actions` | add `JobClass::Mrg => &[]` (or the mrg action set) |
| `crates/portuale-agent-proto/src/validate.rs:422-429` | `check_positional` | add `JobClass::Mrg => is_set(text) \|\| parse_atom(text).is_some()` |

Non-exhaustive uses that need **no** arm but that must still be reviewed:

- `validate.rs:296` `matches!(action, JobClass::Select | JobClass::Deselect)` — emerge-only, untouched.
- `validate.rs:303` `class.unwrap_or(JobClass::Update)` — emerge-only.
- `validate.rs:309-313` `action_class` — constructs emerge choices only; mrg is a fixed class, no action detection needed.
- `validate.rs:57-113` `ALLOWED` — keyed by emerge class; **leave `Mrg` out** (see §1).

Downstream consumers that switch on the *rule string*, not on `JobClass`, and therefore need a `"mrg"` entry to work:

- `crates/portuale-agent/src/auth.rs:162` `rule_name(validated.class)` → `RuleSet::keeps(rule)` (`allowlist_file.rs:44-46`).
- `crates/portuale-agent/src/allowlist_file.rs:163` `rule_options(rule)` and `:158` `RULES` lookup — `rule_options("mrg")` must return the mrg long names or an administrator cannot narrow the mrg row in the allowlist file (`allowlist_file.rs:144-178`).

Related, non-`JobClass`, mrg-aware spot already in the agent (for context, no change needed): `crates/portuale-agent/src/runner.rs:1132` `merges_packages` already lists `"mrg"` among the merging programs, and `tests/runner.rs:2303` pins it.

**`docs/portuale-agent-network.md:136-138`** lists the rule names ("A rule is one of ..."); this doc line must gain `mrg` or the docs will disagree with `RULES`.

---

## 4. How `user_extra` indexes work for `emerge`

`user_extra` is `Option<Vec<usize>>` — indices into `RunRequest.argv` of the words that came from the client's **free text** (`crates/portuale-agent/src/meta.rs:60-62`). The pipeline:

1. `AllowlistValidator::validate` (`auth.rs:250-258`) shifts argv indexes to *args-relative* indexes by subtracting `program_words` (`checked_sub`) and dropping indexes outside `args`:
   ```rust
   let args = &request.argv[program_words..];
   let user_extra: Vec<usize> = request.user_extra.as_deref().unwrap_or_default()
       .iter().filter_map(|i| i.checked_sub(program_words))
       .filter(|i| *i < args.len()).collect();
   validate_argv(applet, args, &user_extra)
   ```
2. In `validate_emerge` (`validate.rs:247-255`) an option token whose `index` is in `user_extra` **and** whose long name `changes_command` (`:319-324`: the emerge `actions` plus anything of `Kind::Action`) is refused with `REASON_CHANGES_COMMAND` = `"changes the command"` (`:192`).
3. `detect_class` (`validate.rs:281-304`) **skips** `user_extra` tokens, so a user word cannot choose the job class.
4. The agent may prepend its own options (e.g. `--ignore-default-opts`) and shifts `user_extra` with the insertion (`crates/portuale-agent/src/options.rs:19-38`; exercised at `runner.rs:643`).

**Same rule for `mrg`:** convert argv→args indexes in `auth.rs` as today (the subtraction already handles `mrg`=1 word and `portuale mrg`=2 words); refuse a user-typed word that changes the command; user words must not select behaviour. The class is fixed (`Mrg`), so no `detect_class` equivalent is needed, but the command-change refusal still applies — see the security caveat in OWNER QUESTION, because for mrg "changes the command" is broader than for emerge (the remote target is a command selector).

---

## 5. Which program words the new class takes

`split_program` (`crates/portuale-agent/src/auth.rs:307-345`) compares the **lexically normalised** first word (`lexical_normalize`, `:350-365`) against `<bin_dir>/<name>` (`bin_program`, `:368-376`). `bin_dir` is `<EPREFIX>/usr/bin`, lexically normalised (`auth.rs:109-119`), and `""` when the prefix is bad (`:90-95`). Today:

```
$ sed -n '317,344p' crates/portuale-agent/src/auth.rs
let at = |name: &str| bin_program(bin_dir, name);
if normalized == at("emerge") { Ok(("emerge", 1)) }
else if normalized == at("portuale") {
    if argv.get(1).map(String::as_str) == Some("emerge") { Ok(("emerge", 2)) } else { Err(refused()) }
} else if normalized == at("sestante") { ... }
else if normalized == at("revdep-rebuild") { Ok(("revdep-rebuild", 1)) }
...
```

**For `mrg`:** add `at("mrg")` → `("mrg", 1)`, and extend the `at("portuale")` branch with `Some("mrg")` → `("mrg", 2)`. The trusted words are therefore `<EPREFIX>/usr/bin/mrg` and `<EPREFIX>/usr/bin/portuale mrg` (e.g. `/usr/bin/mrg --getbinpkgonly --remote-hostname h` or `/usr/bin/portuale mrg ...`). A relative or foreign path (`mrg`, `./mrg`, `/tmp/evil/mrg`) is refused at the program word, exactly as `emerge` is now (see `auth.rs:595-611`). This is the same rule the runbook's S2 asks for, and it matches the runner already treating `mrg` as a merger (`runner.rs:1132`).

---

## 6. Documentation/code disagreements found (rule: follow code, list them)

1. **`docs/remote-merge.md` advertises two `remote_*` options that do not exist in `mrg.rs::OPTIONS`:**
   - `--remote-keep-workdir` — `docs/remote-merge.md:285` and `:368`
   - `--remote-jobs` — `docs/remote-merge.md:376`

   ```
   $ grep -rn 'remote.jobs\|remote_jobs\|remote.keep.workdir\|remote_keep_workdir\|keep-workdir' \
         crates/portuale/src/mrg.rs crates/portuale/src/remote/*.rs
   (no output, exit 1)
   ```

   Therefore the accepted-options table above is derived **only** from `mrg.rs::OPTIONS` (21 options). `--remote-keep-workdir` and `--remote-jobs` must **not** be admitted by the validator; they are stale doc rows. (They are also not in `mrg`'s option table, so admitting them would let a word reach the binary that it rejects.)
2. `docs/remote-merge.md:255-256` says "`--remote-*` goes only in the `mrg` applet" while `docs/remote-merge.md` still lists the two phantom options above — the option table in that file is **not** a reliable oracle for the accepted set; `mrg.rs::OPTIONS` is.
3. `docs/portuale-agent-network.md:136-138` enumerates the rule names and does not yet include `mrg` (expected; the Docs phase adds it).

---

## OWNER QUESTION

1. **`user_extra` "changes the command" set for `mrg` is broader than for `emerge`.** For emerge the predicate is only the action options (`validate.rs:319-324`). For `mrg`, a trailing user-typed `--remote-hostname X` (clap `ArgAction::Set`, last wins) could re-point the remote run, and `--remote-transport=local`, `--remote-binpkg`, `--vdb-*`/`--future-options` could change what is executed. "Same `user_extra` rule as for `emerge`" literally means actions only. Should the mrg command-change set also include the target/behaviour-selecting options (`--remote-hostname`, `--remote-transport`, `--remote-binpkg`, `--vdb-backend`, `--vdb-path`, `--future-options`)? This is the one security-relevant gap the brief's "same rule" wording leaves open.
2. **Absolute-path policy for `--remote-root`, `--remote-binpkg`, `--remote-ledger-dir`, and the `--remote-config-protect(-mask)` word lists.** The backlog names absolute paths explicitly only for `--remote-key-file`, `--remote-portuale-binary`, `--remote-portuale-dir`, `--remote-workdir`, and placements only for `--remote-etc-portage`/`--remote-vdb`. The current runtime code does not enforce absolute paths for `--remote-root`, `--remote-binpkg`, `--remote-ledger-dir`, and treats the config-protect lists as raw strings (`remote/mod.rs:338,357-365,388,395`). Should the agent validator enforce absolute paths for these too, or mirror the runtime's looser check?
3. **`--remote-hostname` presence.** Owner makes `--getbinpkgonly` mandatory for the class, but does not say whether `--remote-hostname` is mandatory. The `mrg` binary itself refuses other `--remote-*` without it (`remote/mod.rs:293-298`). Should the agent class also require `--remote-hostname` when any other remote option is present, or leave that to the binary?
4. **Cross-item interaction:** the pinned accepted-set test (S3) for #1022 will list 21 `remote_*` names; item #1025 later adds `--remote-list-installed`. Confirm the pin is expected to be extended in #1025's commit (no conflict), so the two items don't deadlock on the pin.

LLM/evidence/02.1022-1028/1022/research.md

## Owner decisions 2026-12-08 (manager check + owner answers, gate the phase-T tests)

- Table completeness (manager): all 21 `remote_*` ids of `mrg.rs::OPTIONS`
  appear in the §2 table; `--getbinpkgonly` REQUIRED. Phase R exit rule met.
- Q1 — `user_extra` command-change set for `mrg`: **action + target/behaviour**.
  Refuse a user-typed word that is an action OR one of `--remote-hostname`,
  `--remote-transport`, `--remote-binpkg`, `--vdb-backend`, `--vdb-path`,
  `--future-options`.
- Q2 — absolute-path policy: **mirror the runtime**. Absolute paths enforced
  only where the entry names them (`--remote-key-file`,
  `--remote-portuale-binary`, `--remote-portuale-dir`, `--remote-workdir`)
  plus the `server:`/`client:` placements; `--remote-root`,
  `--remote-binpkg`, `--remote-ledger-dir`, `--remote-config-protect(-mask)`
  keep the runtime's looser check.
- Q3 — `--remote-hostname`: **required by the agent class** when any other
  remote option is present (in addition to the binary's own refusal).
- Q4 (planning, no owner input needed): #1025 will extend the pinned set with
  `--remote-list-installed`; ordered items, no deadlock.

## Owner/manager answers to phase-T OWNER QUESTIONs (2026-12-08, before phase C)

1. Test 11 (Q3 hostname-required pin): KEEP. Q3 is an owner decision and must
   stay pinned; the test is same-item uncommitted work.
2. Pin reading CONFIRMED: exactly 21 `remote_*` + `--getbinpkgonly` admitted
   (deny-by-default allowlist); `--vdb-backend`/`--vdb-path`/`--future-options`
   refused "not allowed for this job" when agent-typed, "changes the command"
   (pre-table Q1 check) when user-typed. Both refuse; messages name the reason.
3. Test 9 action case: reading CORRECT — no mrg action is admitted, so no
   admitted action exists for a user to type; the Q1 set covers
   target/behaviour words.
