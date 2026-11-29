#!/bin/bash
# usage: mkfixtures848.sh FIXTURES_REPO ; writes the #848 fixtures (ebuild + real md5-cache entry each).
R=${1:-/home/vivo/repo/PORTUALE/pmtest/fixtures/repo}
fx() { # cat/pn-ver DESCRIPTION RDEPEND
  local cat=${1%%/*} pf=${1#*/}; local pn=${pf%-[0-9]*}
  mkdir -p "$R/$cat/$pn" "$R/metadata/md5-cache/$cat"
  local f="$R/$cat/$pn/$pf.ebuild"
  { echo 'EAPI=8'; echo "DESCRIPTION=\"$2\""; echo 'SLOT="0"'; echo 'KEYWORDS="amd64"'; [ -n "$3" ] && echo "RDEPEND=\"$3\""; } > "$f"
  { echo 'DEFINED_PHASES=-'; echo "DESCRIPTION=$2"; echo 'EAPI=8'; echo 'KEYWORDS=amd64'; [ -n "$3" ] && echo "RDEPEND=$3"; echo 'SLOT=0'; echo "_md5_=$(md5sum "$f" | cut -d' ' -f1)"; } > "$R/metadata/md5-cache/$cat/$pf"
}
B='!<dev-libs/p569prov-5.44'
# `||` alternatives: the first arm's owner blocks the provider, the second arm does not.
fx dev-libs/p848blk-1 "fixture package: #848 blocker owner (blocks the old provider), first arm of a ||" "$B"
fx dev-libs/p848alt-1 "fixture package: #848 second arm of a ||, no blocker" ""
fx dev-libs/p848top-1 "fixture package: #848 world package with a || of an owner and an alternative" "|| ( dev-libs/p848blk dev-libs/p848alt )"
# an owner reached only as a dependency: -2 blocks, -1 does not.
fx dev-libs/p848own-1 "fixture package: #848 dependency-only blocker owner, older version without the blocker" ""
fx dev-libs/p848own-2 "fixture package: #848 dependency-only blocker owner, newer version that blocks the old provider" "$B"
fx dev-libs/p848dep-1 "fixture package: #848 world package that needs a blocker owner as a plain dependency" "dev-libs/p848own"
fx dev-libs/p848depx-1 "fixture package: #848 world package that needs the newer blocker owner only" ">=dev-libs/p848own-2"
