#!/bin/bash
# usage: health.sh BIN OUTDIR ROOT... ; mrg --plan-world --json plan + health_checker.py --vdb on the root's vdb (frozen fixtures /var/tmp/827/fx, roots /var/tmp/827/roots)
F=/var/tmp/827/fx; export PORTAGE_CONFIGROOT=$F
export PORTAGE_REPOSITORIES="$(cat $(find $F/etc/portage/repos.conf -type f | sort) | awk 1)"
B=$1; O=$2; shift 2; mkdir -p $O
for rn in "$@"; do r=/var/tmp/827/roots/$rn
  env ROOT=$r PORTAGE_RUNNING_ROOT=$r DISTDIR=$F/distfiles $B/mrg --plan-world --json --sort depend -v >$O/$rn.plan.json 2>$O/$rn.plan.err
  python3 /home/vivo/repo/PORTUALE/pmtest/pytests-contract-suite/health_checker.py --vdb $r/var/db/pkg $O/$rn.plan.json >$O/$rn.health.txt 2>&1; echo "$rn rc=$?" >> $O/health.rc
done
