# crates/portuale/src/ebuild_phases/phase_notes.rs

## struct PhaseNotes
#1439. One way for portuale's own notices and errors of a phase (`.la`, `.desktop`, symlink into `${D}`, soname links, build-log scan, unexpected exit, `CHOST`/`SLOT` differences): the line an `eqawarn` or `eerror` prints, plus `${T}/logging/<phase>`, so `PORTAGE_ELOG_SYSTEM` and the `Messages for package` block see it. Portage: elog/messages.py, `_elog_base`.
