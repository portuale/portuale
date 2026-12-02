# 02.953 S0 — host `portageq pquery --repo` legs

Oracle: host Portage 3.0.83 (`portageq --version` -> `Portage 3.0.83`, rc 0;
same tree as `3rdparty/portage`). Relevant source: `bin/portageq`
`def pquery` (`:1089-1270`, repo filter at `:1158-1160`, atom `::repo`
skip at `:1222`), `add_pquery_arguments` (`:1295-1344`, `--repo` at
`:1306-1308`).

Scratch config (host `/etc/portage` untouched): `/tmp/opencode/r953/`
with `root/etc/portage/repos.conf/repos.conf` defining two repos —
`repo1` (one package, `dev-libs/p863digest` 1.0 + 2.0, copied from the
`fixtures/repo` package of the same name plus its `md5-cache` entries)
and `repo2` (one package, `dev-libs/abk0a` 1-3, same source). Each repo
has `profiles/{repo_name,categories,default/make.defaults}` and
`metadata/layout.conf`; `make.conf` sets `ARCH`/`ACCEPT_KEYWORDS=amd64`.
All runs: `PORTAGE_CONFIGROOT=$S/root ROOT=$S/root portageq <args>`.
Raw bytes per leg in `legs/legN.{out,err}`.

Findings (stdout/stderr byte counts verified with `wc -c`):

1. `pquery dev-libs/p863digest` -> rc 0, stdout 48 B
   (`dev-libs/p863digest-1.0\ndev-libs/p863digest-2.0\n`), stderr 0 B.
   Baseline: the package lives in repo1.
2. `pquery --repo repo1 dev-libs/p863digest` -> rc 0, same 48 B, stderr 0 B.
   The filter keeps the owning repo.
3. `pquery --repo repo2 dev-libs/p863digest` -> rc 0, stdout 0 B,
   stderr 0 B. Miss shape: rc 0 with no output, not an error.
4. `pquery --repo nosuchrepo dev-libs/p863digest` -> rc 1, stdout 0 B,
   stderr 625 B: an **unhandled `KeyError` traceback**
   (`legs/leg4.err`; `portageq:1159` -> `config.py:1414`
   `return self.prepos[repo_name]`, `KeyError: 'nosuchrepo'`).
   No designed error text exists; this is a Portage accident (compare the
   graceful unknown-repo shape of `get_repo_path`: empty line, rc 1).
5. `pquery dev-libs/p863digest::repo1` -> rc 0, same 48 B, stderr 0 B.
6. `pquery dev-libs/p863digest::repo2` -> rc 0, stdout 0 B, stderr 0 B.
   The atom's own `::repo` filters by itself.
7. `pquery --repo repo1 dev-libs/p863digest::repo1` -> rc 0, same 48 B.
   Agreeing `--repo` and `::repo` compose.
8. `pquery --repo repo1 dev-libs/p863digest::repo2` -> rc 0, 0 B out/err.
9. `pquery --repo repo2 dev-libs/p863digest::repo1` -> rc 0, 0 B out/err.
   A conflicting `::repo` is the miss shape (rc 0, silent), not an error
   (`atom.repo != repo.name` skips the repo at `:1122`).
10. `pquery --repo repo1` (no atom) -> rc 0, same 48 B. The filter also
    scopes the no-atom full listing to that repo.

Note: `PORTAGE_CONFIGROOT` alone still exposes the host `gentoo` repo
(`/.gentoo/repos/gentoo`) in `portdb.repositories`; it holds neither
scratch package, so no leg output is affected.
