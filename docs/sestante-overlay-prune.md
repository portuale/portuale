# `sestante overlay-prune`: remove overtaken overlay packages

An overlay often starts as a copy of a few ebuilds from the main repository,
revbumped to get ahead of it. Later the main repository catches up and the
copies are only noise. `overlay-prune` lists them and, when asked, deletes them.

## Usage

```sh
sestante overlay-prune my-overlay              # list only
sestante overlay-prune my-overlay --delete     # list and delete
```

| Argument | Meaning |
|---|---|
| `<repository>` | The secondary repository, by `repos.conf` name or path. |
| `--against REPO` | The primary repository. Default: the main one. |
| `--by-slot` | Compare versions within the same slot only. |
| `--delete` | Delete the packages listed as `remove`. |
| `--ask` | List, then ask before deleting. |
| `--no-git` | Delete even where git cannot bring the files back. |

Only packages both repositories have are listed. Exit status: `0` done; `2`
usage, repository, read or delete error.

## The rule

The package is the unit: it goes as a whole, or stays with all its versions.
It goes when every ebuild of it has a replacement in the primary repository:

- with the same or a higher version, revision included;
- keyworded at least as well on every architecture the overlay ebuild has;
- with every USE flag (`IUSE`) of the overlay ebuild, so a copy that adds,
  say, a newer Python target stays;
- not live, and not masked in the primary's `profiles/package.mask`.

It stays when any of these holds:

- its directory has a `.keep` file;
- an ebuild is live, or has no keyword;
- an ebuild has no current `metadata/md5-cache` entry (refresh the overlay's
  cache, for example with `egencache --repo my-overlay --update`);
- a staying overlay ebuild needs a version of it the primary does not have;
- git shows changed, untracked or ignored files in it, or cannot answer.

`(differs)` marks a same-version ebuild whose text is not the primary's: it may
hold local changes. Add `.keep` to keep it. `[...]` notes that a version is
installed from the overlay, or that a setting names the package.

## What is deleted

The package directory, its `metadata/md5-cache` entries and a category left
empty. Eclasses are never touched, and nothing is committed.
