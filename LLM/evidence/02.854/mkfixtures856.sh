#!/bin/bash
# usage: mkfixtures856.sh FIXTURES_REPO ; writes the #856 fixtures (ebuild + real md5-cache entry each).
R=${1:-/home/vivo/repo/PORTUALE/pmtest/fixtures/repo}
fx() { # cat/pn-ver DESCRIPTION RDEPEND
  local cat=${1%%/*} pf=${1#*/}; local pn=${pf%-[0-9]*}
  mkdir -p "$R/$cat/$pn" "$R/metadata/md5-cache/$cat"
  local f="$R/$cat/$pn/$pf.ebuild"
  { echo 'EAPI=8'; echo "DESCRIPTION=\"$2\""; echo 'SLOT="0"'; echo 'KEYWORDS="amd64"'; [ -n "$3" ] && echo "RDEPEND=\"$3\""; } > "$f"
  { echo 'DEFINED_PHASES=-'; echo "DESCRIPTION=$2"; echo 'EAPI=8'; echo 'KEYWORDS=amd64'; [ -n "$3" ] && echo "RDEPEND=$3"; echo 'SLOT=0'; echo "_md5_=$(md5sum "$f" | cut -d' ' -f1)"; } > "$R/metadata/md5-cache/$cat/$pf"
}
# a world package that the world keeps, and a world package whose newer version blocks it
fx dev-libs/p856kept-1 "fixture package: #856 package the world keeps" ""
fx dev-libs/p856own-1 "fixture package: #856 blocker owner, old version without the blocker" ""
fx dev-libs/p856own-2 "fixture package: #856 blocker owner, new version that blocks p856kept" "!dev-libs/p856kept"
# the refusals: a world package with one version only, blocked by an installed holder / blocking a kept package
fx dev-libs/p855only-1 "fixture package: #855 world package with one version, blocked by an installed holder" ""
fx dev-libs/p856solo-1 "fixture package: #856 blocker owner with one version, blocks p856kept" "!dev-libs/p856kept"
