#!/bin/sh
# Run one S0 capture in the shape built by setup-1010.sh.
#
# Usage: sh run-1010.sh <portage-emerge|portage-ebuild-link|portage-ebuild-target|portuale-emerge|portuale-ebuild-link>
#
# Every capture truncates out/phase.txt first, so the file always holds the
# values of the last run. Raw stdout/stderr is merged and left in
# out/<case>.log.
set -eu

BASE=${BASE:-/var/tmp/opencode/1010-s0}
GENTOO=${GENTOO:-/var/db/repos/gentoo}
PROFILE=${PROFILE:-$GENTOO/profiles/default/linux/amd64/23.0}
BIN=${PORTUALE_BIN:-/home/vivo/repo/PORTUALE/portuale-1010/target/release/portuale}
CASE=${1:?usage: run-1010.sh <case>}
OUT=$BASE/out
RECORD=$OUT/phase.txt

: > "$RECORD"

common_env() {
    export PORTAGE_CONFIGROOT=$BASE/cfg
    export PORTAGE_TMPDIR
    export DISTDIR=$BASE/distfiles
    export FEATURES="-sandbox -usersandbox"
    export GENTOO_MIRRORS=
    unset PORTAGE_LOGDIR
}

portage_emerge() {
    PORTAGE_TMPDIR=$BASE/tmp-portage
    export PORTAGE_TMPDIR ROOT=$BASE/root-portage
    common_env
    PYTHONUNBUFFERED=1 PYTHONHASHSEED=0 emerge --oneshot --nodeps cat-a/pkg
}

portage_ebuild() {
    PORTAGE_TMPDIR=$BASE/tmp-portage
    export PORTAGE_TMPDIR
    unset ROOT
    common_env
    PYTHONUNBUFFERED=1 PYTHONHASHSEED=0 ebuild "$1" clean install
}

portuale_emerge() {
    PORTAGE_TMPDIR=$BASE/tmp-portuale
    export PORTAGE_TMPDIR ROOT=$BASE/root-portuale
    common_env
    "$BIN" emerge --oneshot --nodeps cat-a/pkg
}

portuale_ebuild() {
    PORTAGE_TMPDIR=$BASE/tmp-portuale
    export PORTAGE_TMPDIR
    unset ROOT
    common_env
    "$BIN" ebuild "$1" clean install
}

log=$OUT/$CASE.log
{
    echo "argv: $CASE"
    echo "date: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    command -v emerge >/dev/null 2>&1 && echo "emerge: $(emerge --version | head -1)"
    [ -x "$BIN" ] && echo "portuale: $BIN $(stat -c %y "$BIN")"
} > "$log"

status=0
case $CASE in
    portage-emerge)
        portage_emerge >> "$log" 2>&1 || status=$?
        ;;
    portage-ebuild-link)
        portage_ebuild "$BASE/overlay/cat-a/pkg/pkg-1.ebuild" >> "$log" 2>&1 || status=$?
        ;;
    portage-ebuild-target)
        portage_ebuild "$BASE/main/cat-b/pkg/pkg-1.ebuild" >> "$log" 2>&1 || status=$?
        ;;
    portuale-emerge)
        portuale_emerge >> "$log" 2>&1 || status=$?
        ;;
    portuale-ebuild-link)
        portuale_ebuild "$BASE/overlay/cat-a/pkg/pkg-1.ebuild" >> "$log" 2>&1 || status=$?
        ;;
    *)
        echo "run-1010: unknown case $CASE" >&2
        exit 2
        ;;
esac

{
    echo "exit: $status"
    echo "--- phase record ---"
    cat "$RECORD" 2>/dev/null || echo "(no phase record)"
} >> "$log"

echo "case $CASE exit $status"
cat "$log"
exit "$status"
