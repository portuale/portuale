# 02.949 S0 — `EBUILD_DEFAULT_OPTS` split rule + `--ignore-default-opts`

Method (2026-12-01, host Portage 3.0.83): scratch repo copies + host
`ebuild`; transcripts in this dir (`01`–`06` host, `07` portuale). Key trap
found mid-capture: **env FEATURES merges incrementally** — verify
`--skip-manifest` effects against the strict-failing noAUX tree from 02.947
(rc 1 without the var).

## Files in this dir

- `01-bare.txt` — bare `ebuild`: `error: missing required args`, rc 2.
- `02-skip-manifest.txt` — `EBUILD_DEFAULT_OPTS="--skip-manifest"` on the
  noAUX tree: rc 0, no check lines, empty stderr (digestcheck skipped).
- `03-quoted.txt` — `EBUILD_DEFAULT_OPTS='"--skip-manifest"'`: rc 0,
  identical (quotes stripped, not literal).
- `04-spaces.txt` — `"--skip-manifest --debug"`: rc 0 AND 93 `set -x`
  trace lines (both tokens effective → spaces split).
- `05-bad-option.txt` — `"--bogus-opt-xyz"`: `ebuild: --bogus-opt-xyz:
  does not end with '.ebuild'`, rc 1 (the unknown optional becomes
  `pargs[0]`, refused by the suffix check — never an argparse error).
- `06-ignore-flag.txt` — `--ignore-default-opts` in ARGV drops the var
  (strict rc 1 returns); the same flag INSIDE the var does NOT
  self-suppress (rc 0, skip applied).
- `07-portuale-env-ignored.txt` — portuale ignores the variable entirely:
  `--version` in env still `missing required args` rc 2 (no version
  printed); digest with/without `--skip-manifest` byte-identical rc 0;
  `--bogus-opt-xyz` in env still digests rc 0 (host refuses rc 1).

## Recorded oracle fact: the split rule (what S1 needs)

`bin/ebuild:108-115`: after the FIRST parse (which alone handles
`--version` — so `--version` in the variable NEVER fires, and the
ignore-flag decision also uses only the first parse of raw argv), when the
flag is absent, `default_opts = shlex.split(portage.settings.get(
"EBUILD_DEFAULT_OPTS", ""))` and `parse_known_args(default_opts +
sys.argv[1:])`. I.e. **POSIX shlex split, prepended before argv**
(argparse last-wins gives explicit argv precedence; unknown optionals flow
into the positional slots). S1's `prepend_default_opts` must implement
exactly this: shlex split, prepend, no re-expansion of the result, flag
read from raw argv only.
