# crates/sestante/src/applets/catalyst.rs
`catalyst`, read-only subset. Owner decision 2026-11-30: in scope, low priority; a spec-checking subset before any build driving. catalyst is not installed here and its source was not available: everything below is from memory of its CLI and spec format, own implementation. Every point marked UNSURE is a guess to verify against a real catalyst.

## fn run
- Actions: `--check` (default when `-f SPEC` is given), `--show-config`, `--plan`; they can be combined. `-c FILE` replaces `<root>/etc/catalyst/catalyst.conf`. `-C key=value` (repeatable, also `--cli`) adds or overrides a spec key (UNSURE: catalyst's `-C` is the command-line key override; here it is applied after parsing, line 0). `-d`, `-v` accepted and ignored. `-V` prints a one-line version.
- Build-driving options `-s/--snapshot`, `-a`, `-p`, `-P` exit 2 with "is not done". Running a target is never done.
- Exit 0 clean, 1 an `error` finding (warnings do not count), 2 usage, unreadable file or an action not done. The spec and `-c` paths are read as given, not under `--root`; `--root` is used for the config default and for absolute paths named inside the spec.
- Output: text `FILE:LINE: kind: message` (no line number when 0), or `--json` one object per finding or step with `kind` (`error`, `warning`, `config`, `step`), `line`, `key`, `message`. Everything goes to stdout.

## fn parse_spec
- Format (UNSURE in detail): `key: value`; an indented line continues the previous key (joined with a space); `#` comments and blank lines skipped; keys limited to letters, digits and `_/.-`. A `[name]` header starts a list whose following lines are items (no colon needed) until the next header or `[end]`/`[/name]` (UNSURE: the real section syntax and its terminator). A repeated key is a warning, last value wins (UNSURE: catalyst's own rule).

## fn check_spec
- Required keys (UNSURE, from the usual catalyst 3 specs): stage1-4, livecd-stage1/2, embedded, netboot, netboot2, tinderbox need `version target subarch rel_type profile snapshot source_subpath`; `snapshot` needs `version target`. The per-target extras (livecd `boot/kernel`, `livecd/*`, stage4 package lists, `snapshot_treeish` in newer catalyst) are not checked. Unknown target is an error; the target list is the one above (UNSURE: not exhaustive for every catalyst version).
- Local paths: keys `portage_confdir`, `portage_overlay`, `files`, `fsscript`, and any `*/files`, `*/fsscript`. An absolute path must exist under `--root` (error); a relative path is only a warning, because catalyst resolves it against the working directory (UNSURE). The seed and snapshot artefacts are not checked for existence.

## fn config_items
- `key = value` or `key="value"` lines, `#` comments (UNSURE: catalyst.conf is shell-like, and this reader does not handle expansions or multi-line values). Required: `storedir`, `sharedir`, `distdir` (error when missing). Shown if set, "is not set" otherwise: `options jobs load-average envscript digests contents hash_function compression_mode snapshot_cache repo_basedir` (UNSURE: the key list varies by catalyst version).

## fn plan_items
- Names (UNSURE, catalyst 3 layout): artefact `<storedir>/builds/<rel_type>/<target>-<subarch>-<version>.tar.xz` plus `.DIGESTS` and `.CONTENTS.gz`; chroot `<storedir>/tmp/<rel_type>/<name>`; autoresume `<storedir>/tmp/<rel_type>/.autoresume-<name>`; `packages/<rel_type>/<name>`; `kerncache/<rel_type>/<name>`; seed `builds/<source_subpath>.tar.xz` (suffix may differ); snapshot `snapshots/gentoo-<snapshot>.tar.xz` (older catalyst: `portage-<snapshot>.tar.bz2`). The `.xz` suffix follows no `compression_mode` yet. storedir default `/var/tmp/catalyst` when the config does not set it.

## Step-8 review
No write sites: the applet only reads the spec and the config and checks `exists()`; the tests compare a before/after file snapshot for check and plan and confirm the storedir is not created. Not in the merge path, no VDB lock, no glibc+bash gate.
