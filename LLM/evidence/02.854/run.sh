#!/bin/bash
# usage: run.sh OUTDIR "RESOLVER ARGS" ROOT... ; per root: fast, df, pg runs (text, and --json -v + health_checker.py --vdb on the json).
# frozen fixtures /var/tmp/s854/fx, roots /var/tmp/s854/roots, frozen binary /var/tmp/s854/bin. RESOLVER ARGS e.g. "--update --deep --newuse".
F=/var/tmp/s854/fx; export PORTAGE_CONFIGROOT=$F
export PORTAGE_REPOSITORIES="$(cat $(find $F/etc/portage/repos.conf -type f | sort) | awk 1)"
OUT=$1; ARGS=$2; shift 2; mkdir -p "$OUT"; B=${BIN:-/var/tmp/s854/bin}
HC=/home/vivo/repo/PORTUALE/pmtest/pytests-contract-suite/health_checker.py
for rn in "$@"; do r=/var/tmp/s854/roots/$rn
  go() { local label=$1; shift; env ROOT=$r PORTAGE_RUNNING_ROOT=$r DISTDIR=$F/distfiles "$@" >"$OUT/$rn.$label.out" 2>"$OUT/$rn.$label.err"; echo $? >"$OUT/$rn.$label.rc"; }
  go fast $B/mrg --plan-world --sort depend
  go df $B/emerge --pretend --getbinpkg=n -v $ARGS @world
  go pg $B/emerge --solver=pubgrub --pretend --getbinpkg=n -v $ARGS @world
  go fastj $B/mrg --plan-world --json -v --sort depend
  go dfj $B/emerge --pretend --getbinpkg=n -v --json $ARGS @world
  go pgj $B/emerge --solver=pubgrub --pretend --getbinpkg=n -v --json $ARGS @world
  for l in fast df pg; do python3 $HC --vdb $r/var/db/pkg $OUT/$rn.${l}j.out > $OUT/$rn.$l.health 2>&1; echo $? > $OUT/$rn.$l.hrc; done
  echo "$rn: $(for l in fast df pg; do echo -n "$l rc=$(cat $OUT/$rn.$l.rc) hrc=$(cat $OUT/$rn.$l.hrc) rows=[$(grep -E '^\[ebuild|^\[binary' $OUT/$rn.$l.out | sed -E 's/^\[[a-z]+ +([A-Za-z ]*)\] *([^ ]+).*/\1:\2/' | tr -s ' ' | tr '\n' ',')]; "; done)"
done
