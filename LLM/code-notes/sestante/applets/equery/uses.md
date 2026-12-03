# crates/sestante/src/applets/equery/uses.rs
gentoolkit 0.8.2 `equery uses`: the USE flags of a tree package with their final settings.
## fn run
Flags come from the tree's md5-cache IUSE; U is `Settings::final_for` (IUSE default, globals,
profile, make.conf, package.use, env, force/mask); I is the recorded `USE` of the installed copy of
the same version, else of one in the same slot, else off. `-f` shows forced/masked flags as `M`/`F`
in both columns (quiet form `(+flag)`). Arch flags and forced/masked flags are hidden without `-f`.
Best version = highest with a non-`-` keyword (live ebuilds only when nothing else): there is no
ACCEPT_KEYWORDS/package.mask handling, so it can differ from the original when the user masks or
unmasks versions. Descriptions: metadata.xml / use.local.desc for the package, then global,
else `<unknown>`. Legend goes to stdout once per run (the original writes it to stderr).
