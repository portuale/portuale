# crates/sestante/src/applets/useflags.rs
The USE-flag reader shared by `euse` and `equery uses`: repository descriptions and the make.globals/profile/make.conf/package.use layers.
## fn profile_config
One `Config` per run from `portage_profile::resolve_config` (main repository = `is_main`, else the first one; an unreadable system gives `Config::default()`). It reads the embedded make.globals, the `make.profile` chain, make.conf sourced as shell (`${VAR}`, `source`, directory), `$USE`/`$ACCEPT_KEYWORDS`, `package.use*`, `use.force/mask` with their `.stable.` and `package.` forms, USE_EXPAND (also `NAME: a b` in `package.use`). Only `etc/portage/make.profile` and `etc/portage/make.conf` are looked at, not the legacy `etc/make.*` paths the old reader tried.

## fn settings_config (#1402)
Like `profile_config`, for tools that need no repository (`dispatch-conf`, `etc-update`): when `repos.conf` or `PORTAGE_REPOSITORIES` is configured it resolves the same stack; otherwise an empty repository list uses a placeholder main repository (`<config_root>/var/db/repos/gentoo`) so the embedded `make.globals`, `make.conf` and the calling environment still resolve while the profile chain stays empty. `eroot` is separate from `config_root` (the root whose `etc/profile.env` feeds the env.d layer). Shared helpers `resolve_config_at`/`config_repos` keep `profile_config` unchanged (empty `Config` when no repository resolves).

## fn Settings::load
The `euse` columns come from the config's layers: environment = `env_use_tokens`, make.conf = `conf_use_tokens` (USE_EXPAND values already prefixed), profile defaults = every level's `make_defaults_use`. The `G` column is make.globals' `USE`: `Config::use_tokens` holds it first and then each level's `make.defaults` (also in `profile_use_layers`), so what the levels do not own is make.globals'. The embedded copy sets no `USE`, so on a real system `G` is blank, as on a current Portage; `make_globals_use_fills_the_g_column` covers the plumbing with a hand-built `Config`. The result is env, then make.conf, then profile defaults, then make.globals. Force/mask in the system-wide view are the flat `use_force`/`use_mask` sets (`use.stable.*` depend on a package and are not in it).

## fn Settings::final_for
The per-package answer is `portage_repo::effective_use_flags` over the ebuild's `IUSE` and `KEYWORDS`, so `+flag` defaults, the `USE_ORDER` layers, per-package `package.use` of every level and the stable/keyword-dependent `use.stable.*` and `package.use.stable.*` masks all count. `forced_masked` uses `forced_or_masked_flags` (public, a union of both) and tells the two apart by the result: a pinned flag that is on is forced, off is masked.

## fn Status::render
The column string of gentoolkit's `euse`: result, then environment, make.conf, profile defaults,
make.globals, force, mask. Deliberate difference: the result is mask first, then force, then the
first layer that says something (euse's own script lets the layers win in the other order).
Masked prints a small `m`, forced a capital `F`, as the original does for masked flags.

## fn metadata_flags
Minimal `<use><flag name=..>` scanner (no XML crate): English `<use>` blocks only, inner tags
stripped, entities decoded, white space collapsed. `use.local.desc` fills what metadata.xml lacks.

## fn settings_config: a configuration that cannot be read
- 2026-12-27: returns an error instead of the defaults. With an unterminated quote in `make.conf`, `eclean-pkg` scanned `/var/cache/binpkgs` instead of the configured `PKGDIR`, and `dispatch-conf`/`etc-update` lost the user's `CONFIG_PROTECT`. `profile_config`, used by the queries, still falls back to an empty configuration.
