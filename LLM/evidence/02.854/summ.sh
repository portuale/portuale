#!/bin/bash
# usage: summ.sh OUTDIR ROOT... ; per planner: rc, merge rows, uninstall rows, block rows, new health failures
D=$1; shift
for r in "$@"; do for l in fast df pg; do
  echo "$r $l rc=$(cat $D/$r.$l.rc) built=[$(grep -E '^\[ebuild' $D/$r.$l.out | sed -E 's/^\[[a-z]+ +[A-Za-z ]*\] *([^ ]+).*/\1/' | sed 's/dev-libs\///;s/::testrepo//;s/:0$//' | tr '\n' ' ')] $(grep -E '^\[uninstall|^\[blocks' $D/$r.$l.out | sed -E 's/ to \/.*//' | tr '\n' ';') err=$(head -c 160 $D/$r.$l.err | tr '\n' ' ') newfail=$(python3 $(dirname $0)/nf.py $D/$r.$l.health 2>/dev/null | tr '\n' ' ')"
done; done
