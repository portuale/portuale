# crates/portage-binpkg/src/lib.rs
The `$PKGDIR` directory-scan fallback: per-format binpkg readers and shared helpers.

## module
- Ports Portage's `bintree._populate_local` (see `LLM/agent-context.md`). Every other binary-package path in this portuale is `<pkgdir>/Packages`-index driven and format-agnostic, so a `gpkg`/`xpak` listed in an index already resolves for `--pretend`. What the index reader can't do is the "no trusted index" branch: when `$PKGDIR` holds binpkg files but no `Packages`, open each file, read its own embedded metadata, and build the pool from that. That needs a real per-format reader -- this module has both.
- `read_gpkg_metadata` ports `gpkg.get_metadata()`: a `.gpkg.tar` is a plain tar container; find/decompress the inner `metadata.tar` and read each `metadata/<KEY>` member. The inner `metadata.tar` is read in process with the `tar` crate (`#58`, K0). A member is judged from its own header (regular/unknown type yields bytes, symlink/hardlink resolves inside the archive, anything else errors), exactly Portage's `tarfile.extractfile`, so no symlink is followed and no FIFO/device is opened. The outer container and the `image.tar` unpack still shell out to `tar`; the compressors stay subprocesses, the same "shell out to the real tool" stance every other real-execution path here takes (`wget`/`ldconfig`/`scanelf`/`bash`/`brush`/the compressors `ebuild_package.rs` already runs); `tar` and the compressors are hard Gentoo requirements anyway.
- `read_xpak_metadata` ports `xpak.tbz2.scan`: the self-describing `XPAKPACK…XPAKSTOP…STOP` trailer appended after the image tarball. Pure Rust, no subprocess, reads only the bounded file tail.
- `populate_local_pkgdir` walks `<pkgdir>/<cat>/<pf>.{tbz2,gpkg.tar}` and synthesizes one `Packages`-style entry per file, fast-pathed against any already-parsed `<pkgdir>/Packages` entry whose `_mtime_`/`SIZE` still agree with the live file (Portage's own mtime-staleness revalidation). Output is recomputed each run, so `--pretend` still writes nothing.

## enum BinpkgError
- The two classes Portage's `bintree._populate_local` caller distinguishes (`bintree.py:1185`).
- `Invalid` is Portage's `(PortagePackageException, SignatureException)` catch: the `$PKGDIR` scan prints Portage's own `!!! Invalid binary package: '<path>', <msg>` and skips the file (`populate_local_pkgdir`).
- `Fatal` is what Portage lets propagate (a `KeyError`/`AttributeError`/`RecursionError` from `tarfile`, an inner `tarfile.ReadError`, an `OSError`); the scan aborts.
- The classification mirrors Portage's exception families site by site; the per-site table is `LLM/07.60-gpkg-populate-read-errors.opus.md` section 4. A malformed `.xpak` is the skip class, not `Fatal`: Portage's `tbz2.scan()` returns 0 and `tbz2.get_data()` returns `{}`, then `_populate_local` rejects the missing metadata keys with `InvalidBinaryPackageFormat` and continues. Only a real open/seek/read I/O failure on the xpak stays `Fatal`.

## fn gpkg_compressions
- The `.tar<ext>` suffixes Portage `gpkg.gpkg.ext_list` (`lib/portage/gpkg.py:821-829`) maps to a compression method, paired with that method's own Portage `_compressors` decompress argv (`lib/portage/util/compression_probe.py:10-53`; `{JOBS}` -> `0` = "all cores", Portage's own substitution).

## fn classify_inner_member
- Portage `gpkg._extract_filename_compression` (`gpkg.py:2176`): given an inner member's basename, return `Some(None)` if it is exactly `<want>.tar`, `Some(Some(decompress_argv))` if it is `<want>.tar<ext>` for a known `ext`, or `None` if it names something else.

## struct ScratchDir
- A best-effort temp directory, removed when the guard drops. The `nanos` suffix keeps concurrent reads (e.g. a `$PKGDIR` scan over many files) from colliding -- same shape `ebuild_phases`/`fetch` already use for their own scratch dirs.
- `#514`: `new_in` stages inside a parent directory (same filesystem, so moving entries out is a rename); the image extraction stages inside `dest` and the guard removes it however the unpack goes, leaving `dest` empty on refusal or truncation.

## struct XattrPolicy
- #329. Portage renames the image file into place when both sides share a device (movefile.py:326-330), so every xattr survives whatever `FEATURES` says. Across devices it copies, then `_copyxattr`s (movefile.py:351-358) only under `FEATURES=xattr`, skipping `PORTAGE_XATTR_EXCLUDE` patterns. `_needs_move` (vartree.py:6376-6379) also compares xattrs (`_cmpxattr`) under `FEATURES=xattr`.
- What Portage `movefile()` does with a merged file's extended attributes. portuale always copies (see [`replace_file_atomic`]), so it reproduces both outcomes explicitly.
- `enabled`: `"xattr" in settings.features`. `exclude`: `settings.get("PORTAGE_XATTR_EXCLUDE", "")`.

## struct ScratchDir
- Made by `tempfile` (random name, exclusive creation, mode 0700). The name was pid plus nanoseconds and `create_dir_all` adopted an existing directory: on 2026-12-28 two threads of the unit tests got the same `portuale-xpak-image-*` directory and one `tar` failed; with `--jobs` two packages could have shared one image, and in `/tmp` another user's directory would have been accepted.

## struct ScratchDir (mode)
- #1471 correction: `tempfile` directories are `0777 & umask`, not 0700, unless `permissions` is given. It is given now; `emaint sync` and `gemato` keyrings, the `eix-update` scratch and the binhost index download ask the same way.
