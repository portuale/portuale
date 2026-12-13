# #859 "Left" items: verification (plan 09.859, lane A1)

Worktree: `/var/tmp/b859/portuale`, branch `backlog/859-864-1042`, 2026-12-13.
Build: `cargo build --release -p sestante` rc 0 (2m 31s).

## Items

- quickpkg: backlog `LLM/backlog-tasks-sestante.md:70` (#916) says DONE 2026-12-03. File exists: `crates/sestante/src/applets/quickpkg.rs` (`pub fn run` at line 29). Dispatched from `crates/sestante/src/applets/mod.rs:167-168`.
- qmerge: #917 WITHDRAWN at `LLM/backlog-tasks-sestante.md:71`; #918 CLOSED at `:72`; #919 CLOSED at `:73` (owner decision D5, no qmerge).
- gemato gpg-wrap: #894 DONE 2026-12-03 at `LLM/backlog-tasks-sestante.md:48`. File exists: `crates/sestante/src/applets/gemato/wrap.rs` (`pub fn run` at line 19). Dispatched from `crates/sestante/src/applets/gemato/mod.rs:49`.
- gemato key refresh / WKD: #895 DONE 2026-12-03 at `LLM/backlog-tasks-sestante.md:49`. File exists: `crates/sestante/src/applets/gemato/refresh.rs` (`pub fn network` at line 31, `pub fn wkd_url` at line 79). Used by `wrap.rs:37` and `gemato/verify.rs:12`.
- qmanifest -p: **confirmed present** (see below). Option handling in `crates/sestante/src/applets/qmanifest.rs`: usage line 19 (`qmanifest -g [-s KEY] [-p] ...`), `KNOWN` list lines 20-, `-p` comment lines 87-88 (check mode ignores it), line 149-150 (generate reads the passphrase from stdin when `-s` and `-p` are both given), `read_passphrase` at line 225, `-p` signing helper at line 247. Introduced by commits `8bdae7c9` (gemato create/update and qmanifest -g/-s) and `9da38b0a` (#870-#879 close-out, which replaced the older "-p is not supported" refusal with the implementation). Code note: `LLM/code-notes/sestante/applets/qmanifest.md`, section `## -p/--passphrase (#879 slice)`. Tests: `crates/sestante/tests/qmanifest.rs:231` (`--passphrase` in a case), `:325-337` (`passphrase_flag_is_accepted_and_ignored_when_checking`).

Meaning in the original: the host man page `/usr/share/man/man1/qmanifest.1.xz` (portage-utils, `man qmanifest`) says `-p, --passphrase`: "Ask for GPG key password (instead of relying on gpg-agent)", and that with `-p` qmanifest "attempts to read the passphrase from stdin and then pass that passphrase onto gpg", e.g. `echo mypasswd | qmanifest -g -s 0x123567ABC -p /path/to/tree`. The sestante code note and comment repeat that meaning.

## qmanifest -p run

Commands (scratch tree and throwaway GPG home under the session scratchpad, not `/tmp`):

```
sestante qmanifest -h
  usage: qmanifest [-c] [-d|-o] [--distdir DIR] [-q] [repo|dir]...  : check Manifest files
         qmanifest -g [-s KEY] [-p] [-d|-o] repo|dir...  : generate Manifest files
  rc=0

echo pw | sestante qmanifest -g -p TREE          (no -s: unsigned)
  generated TREE: 5 Manifests, 4 files hashed
  rc=0

echo pw | GNUPGHOME=G sestante qmanifest -g -s KEY -p TREE   (throwaway key, passphrase pw)
  generated TREE: 0 Manifests, 4 files hashed
  rc=0
  top Manifest starts: -----BEGIN PGP SIGNED MESSAGE----- / Hash: SHA512

gpg --batch --verify TREE/Manifest
  gpg: Good signature from "scratch test <scratch@example.invalid>" [ultimate]
  rc=0

printf '' | sestante qmanifest -g -s KEY -p TREE
  qmanifest: no GPG password given, gpg might ask for it again
  generated TREE: 1 Manifests, 4 files hashed
  rc=0
```

Result: **confirmed**. `-p` exists, reads the passphrase from stdin when `-s` is also given, and the top `Manifest` is clear-signed by a key that gpg verifies as good. Empty stdin prints the warning named in the code note.

Note on the first grep: the plan's `grep` for `-p` in `qmanifest.rs` found nothing because the option is read as `p.has(&["p", "passphrase"])` (line ~149), not as a `"-p"` literal. The earlier "missing" reading was a grep artefact.

Not part of `-p`, recorded as observed: the `qmanifest` check run after signing printed `checked 5 Manifests, 8 files, 0 failures` and then `Manifest: signature not checked: no keyring at /etc/portage/gnupg`, rc 2. Outside the scope of this task.
