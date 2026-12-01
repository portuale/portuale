# crates/sestante/src/applets/eixview.rs
How `eix` writes a package. Every rule here was found by comparing with the real `eix -n` over the whole tree of this host with an empty configuration (`PORTAGE_CONFIGROOT` and `ROOT` pointing to a root with only a profile symlink and `repos.conf`): `eix`, `eix -c`, `eix -l` agree except for the `{gpkg}` tag (binary packages are not looked at), and with a copy of the host's installed database also `-I`, `-I -c`, `-I -l`.

## fn stability
Tags: none stable, `~` testing, then in this order `*` (another arch stable), `~*`, `-` (`-arch`), `-*`, `**`. `-amd64 ~x86` is `~*`, `-* arm` is `*`: the minus words only count when nothing else is left.

## fn natural
Flags are sorted like eix's own `natcmp`: digit runs by value, everything else by character, and a name that goes on after two equally long numbers is later than one that ends there (`python3_15` before `python3_14t`). `gfx90a` sorts before `gfx900`, `http-proxy` before `http2`.

## fn available
Without slots (all slot names `0`): one line, sub-slots as `(0/6)` after the version, then ` {flags}`. With slots: one line per slot in order of its oldest version, `(slot)` padded to 7 columns, the flags on a line of their own; a single slot stays on the title line.

## fn iuse_items
`+` when every occurrence of a flag is default-on, `(+)` when only some.

## fn best
Newest unmasked stable version, else newest unmasked `~` version, else none (compact shows `--`). Same as eix with `ACCEPT_KEYWORDS=<arch>` and no user config.

## Deliberate differences
User configuration is never read: no `package.accept_keywords` (`(~)`), `package.mask` (`[m]`), `package.license`, no `{gpkg}`/`{xpak}` binary marks, no `-t`, `-T`, no sets. The date is written `%H:%M:%S %d/%m/%Y`, the form the host's Italian locale gives, whatever the locale.

## fn paint (#867)
Colour is only the leading status mark in bold (`\x1b[1m...\x1b[0m`), and only
when `eix.rs` `colour_on` says so; `--json`, `--format` and `--only-names`
stay plain. There is no house eix colour scheme to follow (host eix 0.36.9
paints through its `eixrc` scheme, far beyond a first slice), so the mark-only
bold is the deliberate difference until plan 09.867 S7 decides the `--format`
colour blocks.
