# crates/sestante/src/common.rs
The options every applet shares, taken off the command line before the applet sees it (#857, plan `09.857-sestante-multicall.opus.md` §1.3 and §2).

## enum Output
- `Text` is the original tool's text; `Json` is JSON Lines, one object per result row. `--json` is sestante's own option, not one of portage-utils or gentoolkit (plan §1.3); each applet's note defines its row shape.

## enum VdbSpec
- `Files` reads `<root>/var/db/pkg`; `Sqlite(PATH)` and `Redb(PATH)` open the corresponding `portage-vdb` backend read-only. The actual open belongs to `ctx::ReadDb` (`ctx.md`). `--vdb` is sestante's own (plan §1.3).

## struct Common
- Carries `vdb`, `host`, `output` and `root` from the front end to the applet. `host` is normally filled by `host::strip` before `split` runs; `split` also understands `--host` for direct callers (`lib.md`, `host.md`).

## fn split
- Consumes `--json`, `--host VALUE`, `--root VALUE` and `--vdb VALUE`, in the separate and `--name=value` spellings; everything else goes back to the applet in order. `--` stops the scan and is passed on with the rest, so the applet's own `args::parse` sees it.
- `--root` defaults to `$ROOT`, else `/`. That follows portage-utils (`applets.h:127-147`, `main.c:782`); the other three options are sestante's own (plan §1.3).
- A repeated option keeps its last value; a missing value is an error. Applets must not define a flag with one of these names (plan §1.3).
- The run's root and whether it came from `ROOT` are kept in a thread-local (`SPLIT_ROOT`) because `Common` is also built directly by unit tests and `Common::root_from_env` must distinguish `ROOT` from an explicit `--root` even when both name the same path. `root_from_env` is true only for a matching `(path, from_env)` pair from the latest `split` on the thread.
- Unit tests: `shared_options_are_removed_and_the_rest_kept_in_order`, `after_double_dash_nothing_is_taken`, `bad_values_are_refused`, `explicit_root_is_not_marked_as_from_the_environment`.

## fn config_root (#1396, moved from cfgprotect)
`PORTAGE_CONFIGROOT` when set and non-empty, else `--root`/`/`. A `ROOT` from the environment names only the target: the config root is Portage's default `/` (since 2026-12-27 also when the target has its own `etc/portage`: its `PKGDIR` was then read as a host path, and `eclean-pkg` cleaned a host directory that no setting of the host names); an explicit `--root` always stays the config root. Shared by `configured_dir`, `cfgprotect::protect_settings` and `dispatch_conf::hooks_dir`. Uses `Common::root_from_env` instead of comparing the root with the current `ROOT` environment value, so an explicit `--root` equal to `ROOT` stays explicit. Grounding for the env-`ROOT` fallback: Portage 327efffc9 defaults `PORTAGE_CONFIGROOT` to `/`, independently of `ROOT`.

## fn configured_dir (#1396, decision D2 of plan 08.1438)
The one resolver of `PKGDIR` (`ConfiguredDir::Pkg`, default `/var/cache/binpkgs`) and `DISTDIR` (`ConfiguredDir::Dist`, default `/var/cache/distfiles`) for every sestante applet. Settings come from `useflags::settings_config(&config_root(common), &common.root)`, so a root without a repository still reads `make.conf` and the calling environment's `PKGDIR`/`DISTDIR` (Portage's `env` layer is the highest config layer; `portage-profile` folds both into the resolved config). `resolve_configured` then applies the owner decision D2: when `ROOT` comes from the environment, both settings are host paths, as `emerge` uses them; an explicit `--root` still joins them below the root (`root.join(path.trim_start_matches('/'))`), keeping the old sestante rule. Callers: `binpkgs::pkgdir` (with `-P` still returned as given; used by `qpkg`, `quickpkg`, `qlist -k`, `qwhich -b`, `equery list -b`), `emaint binhost` and both `eclean` modes. Grounding: Portage 327efffc9 `lib/portage/package/ebuild/config.py` (settings chain, default paths) and `_emerge/actions.py`/`doebuild.py` use `settings["PKGDIR"]`/`["DISTDIR"]` as host paths while `ROOT` selects the installation target. Pinned by `crates/sestante/tests/test_1396_host_paths_with_root_env.rs` (eclean deletes only the host paths, emaint binhost checks/fixes the host index, `qlist -k`/`qwhich -b`/`equery list -b` see the host `PKGDIR`, config root read, and the explicit-`--root` control) and unit test `configured_dir_joins_an_explicit_root_and_keeps_a_host_path`.

## fn parse_vdb
- Accepts exactly `files`, `sqlite:PATH` or `redb:PATH`; an empty path or an unknown backend is refused with the three expected forms. Equal answers from the three backends are pinned by `crates/sestante/tests/applets.rs` (`every_backend_gives_the_same_answers`, `the_new_applets_agree_on_every_backend`, `the_s2_applets_agree_on_every_backend`).
