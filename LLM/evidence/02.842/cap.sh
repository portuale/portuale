#!/bin/bash
# usage: cap.sh OUTDIR ; fixtures /var/tmp/842/fx, roots /var/tmp/842/roots (02.826 mkroots.sh), binary /var/tmp/842/bin.
# Roots pull and a10pin on the default solver at three depths (plain --update, --update --deep, --backtrack=0), text and health.
F=/var/tmp/842/fx
export PORTAGE_CONFIGROOT=$F
export PORTAGE_REPOSITORIES="$(cat $(find $F/etc/portage/repos.conf -type f | sort) | awk 1)"
OUT=$1; mkdir -p "$OUT"; B=/var/tmp/842/bin
HC=/home/vivo/repo/PORTUALE/pmtest/pytests-contract-suite/health_checker.py
run() { # label root argv...
  local l=$1 rn=$2; shift 2; local r=/var/tmp/842/roots/$rn
  env ROOT=$r PORTAGE_RUNNING_ROOT=$r DISTDIR=$F/distfiles "$B/emerge" --pretend --getbinpkg=n "$@" @world >"$OUT/$l.out" 2>"$OUT/$l.err"; echo $? >"$OUT/$l.rc"
  env ROOT=$r PORTAGE_RUNNING_ROOT=$r DISTDIR=$F/distfiles "$B/emerge" --pretend --verbose --json --getbinpkg=n "$@" @world >"$OUT/$l.json" 2>/dev/null
  python3 $HC --vdb $r/var/db/pkg "$OUT/$l.json" >"$OUT/$l.health" 2>&1; echo "rc=$?" >>"$OUT/$l.health"
}
for rn in pull a10pin; do
  run $rn-u $rn --update
  run $rn-uD $rn --update --deep
  run $rn-uD-bt0 $rn --update --deep --backtrack=0
  run $rn-u-bt0 $rn --update --backtrack=0
done
for f in $OUT/*.rc; do echo "$(basename $f .rc) rc=$(cat $f) $(tail -1 ${f%.rc}.health)"; done > $OUT/index.txt
