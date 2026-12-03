# S0.1 — #957: does `pkg_pretend` run before the tree check? (yes)

Question: for a thick repository package whose `.ebuild` is listed in the
Manifest with a stale size/hash, does the up-front `pkg_pretend` pass execute
the ebuild, or does some earlier gate stop it? Today's code calls the tree
check only from the source-build funnels (`check_source_build`), after the
pretend pass; the plan's premise is that the pretend executes first.

## Scratch tree

Base: `../pmtest/fixtures/overlay` copied to
`/tmp/opencode/957-s0/work2/repo`. That repo is thin
(`metadata/layout.conf` = `thin-manifests = true`); the key was dropped,
leaving an empty layout file, which `manifest_settings` reads as thick
(`thin = false`, `use_manifests = true`). The before/after files are
`captures/scratch/layout.before.conf` and `layout.after.conf`.

Added: `profiles/default/{eapi,make.defaults}` (the profile the scratch config
root points at; `profiles/repo_name` `overlay`, `profiles/categories` already
covers `dev-libs`), the probe package `dev-libs/pretendprobe`, and its
`metadata/md5-cache/dev-libs/pretendprobe-1.0`.

`dev-libs/pretendprobe/pretendprobe-1.0.ebuild` (`captures/scratch/`):

```ebuild
EAPI=8
DESCRIPTION="S0 probe: pkg_pretend runs before the GLEP 74 tree check"
SLOT="0"
KEYWORDS="amd64"
S="${WORKDIR}"

pkg_pretend() {
	printf 'PRETEND-RAN\n' > "${PRETEND_MARKER}" || die "cannot write ${PRETEND_MARKER}"
	einfo "PRETEND-RAN"
}

src_install() {
	echo hello > "${T}/hello.txt" || die
	insinto /usr/share/${PN}
	doins "${T}/hello.txt"
}
```

`PRETEND_MARKER` is `/tmp/opencode/957-s0/work2/marker/pretend-ran`, set in
`make.conf` (`captures/scratch/make.conf`); `FEATURES` there removes every
sandbox token so a write outside `${T}` is legal and outlives any tmpdir
cleanup. The md5-cache entry is real and makes the pretend gate run, not skip:

```
DEFINED_PHASES=install pretend
DESCRIPTION=S0 probe: pkg_pretend runs before the GLEP 74 tree check
EAPI=8
KEYWORDS=amd64
SLOT=0
_md5_=6bb85af87c22999bd89d418d0decd5bf
```

`_md5_` is the MD5 of the tampered ebuild below, so `md5_cache_entry_is_valid`
keeps this entry; `EAPI=8` and `pretend` in `DEFINED_PHASES` are exactly what
`source_entry_needs_pretend` (`emerge_build/scheduler.rs:445`) requires, so
that gate returns true.

The Manifest was generated from the **pristine** ebuild with

```
portuale ebuild .../dev-libs/pretendprobe/pretendprobe-1.0.ebuild digest
>>> Creating Manifest for /tmp/opencode/957-s0/work2/repo/dev-libs/pretendprobe
```

then one comment line was appended to the ebuild:

```
# S0 tamper: this comment was appended after the Manifest was written
```

State at capture time:

```
$ stat -c '%s %n' pretendprobe-1.0.ebuild Manifest
422 /tmp/.../repo/dev-libs/pretendprobe/pretendprobe-1.0.ebuild
308 /tmp/.../repo/dev-libs/pretendprobe/Manifest
$ cat Manifest
EBUILD pretendprobe-1.0.ebuild 352 BLAKE2B 99c2cbcdb60278a913476eebe8b12052e2178d27c8a21182d2d0aef99f6a0a48741269556ca8ddf3ae53e9c84e4e909f959cfd0aa8f47de3d21819ce03066343 SHA512 0602c1046f0db9c09ca5873c5dbea6aee10784f2235893f91d42deeb1b235232013dca6896ae165898aa08d5c800086a6993c63e498f66f47e7043c809621426
```

The Manifest still lists the 352-byte, pre-tamper ebuild; the file on disk is
422 bytes with the appended comment. Both size and hash are stale.

## Commands

```
env PORTAGE_CONFIGROOT=$W/config ROOT=$W/root PORTAGE_RUNNING_ROOT=$W/root \
    DISTDIR=$W/distdir PORTAGE_TMPDIR=$W/tmpdir \
    target/release/portuale emerge --ask=n -1 dev-libs/pretendprobe

env PORTAGE_CONFIGROOT=$W/config ROOT=$W/root PORTAGE_RUNNING_ROOT=$W/root \
    DISTDIR=$W/distdir PORTAGE_TMPDIR=$W/tmpdir \
    target/release/portuale emerge --ask=n -1 --buildpkgonly dev-libs/pretendprobe
```

Before each run the marker was removed and the tmpdir cleared. The first run
against the fresh root also printed the one-time `Performing Global Updates`
block; the captures below are the repeat runs, after that state was seeded.

## Result — plain merge

marker before: absent; marker after: present, contents `PRETEND-RAN`.
rc = 1.

stdout (ESC rendered as `\e`; raw bytes in `captures/merge.out`):

```
Calculating dependencies ... done!
Dependency resolution took (backtrack: 0/20).

>>> Running pre-merge checks for dev-libs/pretendprobe-1.0
 \e[32m*\e[0m PRETEND-RAN

>>> Emerging (1 of 1) dev-libs/pretendprobe-1.0::overlay for /tmp/opencode/957-s0/work2/root/
```

stderr (`captures/merge.err`):

```
emerge: dev-libs/pretendprobe-1.0: !!! /tmp/opencode/957-s0/work2/repo/dev-libs/pretendprobe/pretendprobe-1.0.ebuild: size differs (expected 352, got 422) (/tmp/opencode/957-s0/work2/repo/dev-libs/pretendprobe/Manifest)
```

## Result — `--buildpkgonly`

marker before: absent; marker after: present, contents `PRETEND-RAN`.
rc = 1; no binpkg under `${ROOT}/var/cache/binpkgs`.

stdout (`captures/buildpkgonly.out`):

```
Calculating dependencies ... done!
Dependency resolution took (backtrack: 0/20).

>>> Running pre-merge checks for dev-libs/pretendprobe-1.0
 \e[32m*\e[0m PRETEND-RAN

>>> Emerging (1 of 1) dev-libs/pretendprobe-1.0::overlay for /tmp/opencode/957-s0/work2/root/
```

stderr (`captures/buildpkgonly.err`) is the same single line as above with
`size differs (expected 352, got 422)`.

## Reading

The pretend pass ran the ebuild's `pkg_pretend` (it wrote the marker and its
`einfo` was replayed), and only afterwards did the source-build guard refuse
the tree. That is the exposure the plan describes: `pkg_pretend` is a function
of the `.ebuild`, and the `.ebuild` is a file the Manifest is supposed to
verify, so a tampered ebuild is **executed** before GLEP 74 is consulted. The
refusal appears after `>>> Emerging` because the display line is printed before
the per-entry tree check; no phase beyond `clean` + `pretend` ran, no vdb
entry and no binpkg was produced.

Limit, outside this plan: the package Manifest lists the ebuild but not the
eclasses it inherits, so a tampered eclass reaches `pkg_pretend` even with the
check moved ahead of the pass. Not exercised here.

The premise holds, so S2 proceeds; no `NEEDS_CONTEXT`.
