#!/bin/bash
# usage: cap.sh OUTDIR ; frozen fixtures /var/tmp/840/fx, roots /var/tmp/840/roots (02.826 mkroots.sh), binary /var/tmp/840/bin.
F=/var/tmp/840/fx
export PORTAGE_CONFIGROOT=$F
export PORTAGE_REPOSITORIES="$(cat $(find $F/etc/portage/repos.conf -type f | sort) | awk 1)"
OUT=$1; mkdir -p "$OUT"; B=/var/tmp/840/bin
run() { # label root argv...
  local l=$1 rn=$2; shift 2; local r=/var/tmp/840/roots/$rn
  env ROOT=$r PORTAGE_RUNNING_ROOT=$r DISTDIR=$F/distfiles "$B/emerge" "$@" >"$OUT/$l.out" 2>"$OUT/$l.err"; echo $? >"$OUT/$l.rc"
}
R=(--pretend --verbose --getbinpkg=n)
for s in pubgrub default; do
  S=(); [ $s = pubgrub ] && S=(--solver=pubgrub)
  run pull-uD-$s pull "${S[@]}" "${R[@]}" --update --deep @world
  run pull-u-$s pull "${S[@]}" "${R[@]}" --update @world
  run mixpull-uD-$s mixpull "${S[@]}" "${R[@]}" --update --deep @world
  run a10pin-uD-$s a10pin "${S[@]}" "${R[@]}" --update --deep @world
  run a10pin-req544-$s a10pin "${S[@]}" "${R[@]}" =dev-libs/p569prov-5.44
  run a10pin-req544uD-$s a10pin "${S[@]}" "${R[@]}" --update --deep =dev-libs/p569prov-5.44
  run mix-uD-$s mix "${S[@]}" "${R[@]}" --update --deep @world
done
for f in $OUT/*.rc; do echo "$(basename $f .rc) rc=$(cat $f)"; done > $OUT/index.txt
for s in pubgrub default; do
  S=(); [ $s = pubgrub ] && S=(--solver=pubgrub)
  run a826only-uD-$s a826only "${S[@]}" "${R[@]}" --update --deep @world
  run a826mix-prov-$s a826mix "${S[@]}" "${R[@]}" --update --deep dev-libs/p569prov
  run a826mix-world-$s a826mix "${S[@]}" "${R[@]}" --update --deep @world
done
for f in $OUT/*.rc; do echo "$(basename $f .rc) rc=$(cat $f)"; done > $OUT/index.txt
