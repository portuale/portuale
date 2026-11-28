#!/bin/bash
# usage: health-df.sh BIN OUTDIR ROOT... ; default solver and pubgrub: emerge --pretend --verbose --json -uDN @world, then health_checker.py --vdb
F=/var/tmp/826/fx; export PORTAGE_CONFIGROOT=$F
export PORTAGE_REPOSITORIES="$(cat $(find $F/etc/portage/repos.conf -type f | sort) | awk 1)"
B=$1; O=$2; shift 2; mkdir -p $O; : > $O/health.rc
for rn in "$@"; do r=/var/tmp/826/roots/$rn
  for sv in df pg; do
    opt=; [ $sv = pg ] && opt=--solver=pubgrub
    env ROOT=$r PORTAGE_RUNNING_ROOT=$r DISTDIR=$F/distfiles $B/emerge $opt --pretend --verbose --json --update --deep --newuse --getbinpkg=n @world >$O/$rn.$sv.json 2>$O/$rn.$sv.err
    python3 /home/vivo/repo/PORTUALE/pmtest/pytests-contract-suite/health_checker.py --vdb $r/var/db/pkg $O/$rn.$sv.json >$O/$rn.$sv.health.txt 2>&1; echo "$rn/$sv rc=$?" >> $O/health.rc
  done
done
