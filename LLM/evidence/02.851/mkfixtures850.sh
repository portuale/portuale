#!/bin/bash
# usage: mkfixtures850.sh FIXTURES_REPO ; writes the #850 fixtures (ebuild + real md5-cache entry each).
R=${1:-/home/vivo/repo/PORTUALE/pmtest/fixtures/repo}
fx() { # cat/pn-ver DESCRIPTION RDEPEND
  local cat=${1%%/*} pf=${1#*/}; local pn=${pf%-[0-9]*}
  mkdir -p "$R/$cat/$pn" "$R/metadata/md5-cache/$cat"
  local f="$R/$cat/$pn/$pf.ebuild"
  { echo 'EAPI=8'; echo "DESCRIPTION=\"$2\""; echo 'SLOT="0"'; echo 'KEYWORDS="amd64"'; [ -n "$3" ] && echo "RDEPEND=\"$3\""; } > "$f"
  { echo 'DEFINED_PHASES=-'; echo "DESCRIPTION=$2"; echo 'EAPI=8'; echo 'KEYWORDS=amd64'; [ -n "$3" ] && echo "RDEPEND=$3"; echo 'SLOT=0'; echo "_md5_=$(md5sum "$f" | cut -d' ' -f1)"; } > "$R/metadata/md5-cache/$cat/$pf"
}
# a package the world wants, in two versions; an installed package records a blocker on the newer one
fx dev-libs/p850tgt-1 "fixture package: #850 target, old version" ""
fx dev-libs/p850tgt-2 "fixture package: #850 target, new version that an installed package blocks" ""
