# `sestante freeze`: pin installed packages

`sestante freeze` records which packages are installed on one Gentoo system,
with their versions and USE flags, as `/etc/portage` files for another system.

The intended use: a build container compiles the packages and publishes binary
packages; a second system installs those binaries. The container is updated
less often than the second system syncs its repositories. With the files in
place, a sync does not move the frozen packages to versions or flags for which
there is no binary, so they are not rebuilt from source.

## Usage

Run it in the build container:

```sh
sestante freeze --output /var/tmp/freeze @system
```

| Argument | Meaning |
|---|---|
| `--output DIR` | Where to write. Required. |
| `@set`, atom | What to freeze: one or more, for example `@system`, `@world`, a custom set, `dev-lang/rust`. |
| `--with-bdeps` | Also follow `DEPEND` and `BDEPEND`. |

The named packages are frozen together with their installed runtime
dependencies (`RDEPEND`, `PDEPEND`, `IDEPEND`). An atom that is not installed
is reported on standard error and skipped.

Exit status: `0` the files were written; `1` nothing named is installed; `2`
usage, set, database or write error.

The global options `--root` and `--vdb` work as for the other applets.

## Output

`DIR` is laid out like `/etc/portage`. Every file is rewritten on each run.

| File | One line per | Content |
|---|---|---|
| `package.use/zz-freeze` | installed version that has `IUSE` | `=cat/pkg-ver -* flag...`: the `IUSE` flags that are on, `USE_EXPAND` flags included |
| `package.mask/zz-freeze` | package name | `cat/pkg` |
| `package.unmask/zz-freeze` | installed version | `=cat/pkg-ver` |
| `package.accept_keywords/zz-freeze` | installed version without the stable keyword of `ARCH` | `=cat/pkg-ver **` |

Masking the whole name and unmasking the installed versions works for packages
installed in several slots, and also keeps out slots that are not installed
yet. When a name is frozen, all its installed versions are unmasked and frozen.

The files are sorted and carry no date, so `diff` between two runs shows only
real changes.

## Installing on the consumer

Copy the four files into the same directories below `/etc/portage`:

```sh
for d in package.use package.mask package.unmask package.accept_keywords; do
    mkdir -p /etc/portage/$d
    cp /var/tmp/freeze/$d/zz-freeze /etc/portage/$d/
done
```

If `/etc/portage/package.mask` (or one of the others) is a plain file, move it
into a directory of the same name first:

```sh
mv /etc/portage/package.mask /etc/portage/package.mask.old
mkdir /etc/portage/package.mask
mv /etc/portage/package.mask.old /etc/portage/package.mask/00-local
```

To update: rebuild in the container, run `freeze` again, copy the files again.

## Limits

- Only versions and USE flags are pinned. `CHOST`, `CFLAGS` and the profile of
  the consumer must stay compatible with those of the container.
- A package that is not frozen and needs a newer version of a frozen one stops
  the merge with a conflict. Update the container, or remove that name from the
  three version files.
- `package.unmask` also lifts masks added later by the repository for the
  frozen version, for example a security mask. Watch GLSAs separately.
- `emerge --pretend` on the consumer marks frozen packages with `#`: masked,
  then unmasked.
- The command reads the installed-package database and writes only below
  `--output`.
