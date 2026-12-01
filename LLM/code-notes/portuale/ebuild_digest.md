# crates/portuale/src/ebuild_digest.rs
`ebuild digest` / `manifest` (#863 S5-S6).

## module
- Port of `digestgen.py:44-232`, split by step: read versions, decide what to fetch, fetch, build entries, write.
- Existing complete `DIST` entries are kept (Portage's `assume-digests`, a default FEATURE, `make.globals:77`; `digestgen.py:187-190`, `manifest.py:536-556`), so a same-size file that differs from its entry is kept and `ebuild fetch` reports the mismatch. `--force` drops only the entries of the ebuild named on the command line (`bin/ebuild:221-247`).
- A file with no entry is downloaded without any digest check and gets one (Devmanual `general-concepts/manifest`: `ebuild foo.ebuild manifest`).
- Thin repo (`thin-manifests = true`): DIST lines only; any other repo also EBUILD, MISC, AUX (`manifest.py:603-647`). A foreign tag in an existing Manifest is refused naming the line; Portage drops it silently.
- Not done: run-time verification of EBUILD/AUX/MISC, GPG signing, hashes other than BLAKE2B/SHA512 (residues filed in the backlog).

## fn files_to_fetch
- `digestgen.py:99-127`: no entry and no file; entry and a file of another size; incomplete entry and no file.
