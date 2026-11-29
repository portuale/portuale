#!/bin/bash
# usage: mkroots852.sh FROZEN_FIXTURES DEST ; the #854-#856 roots (same builders as 02.844/mkroots852.sh).
F=$1; D=$2
mk() { R=$D/$1; rm -rf "$R"; mkdir -p "$R"; cp -a "$F/var" "$R/var"
  find "$R/var" \( -name '*.lock' -o -name '.portage_lockfile' -o -name '.vdb*' \) -prune -exec rm -rf {} + 2>/dev/null
  python3 "$(dirname "$0")/../02.838/seed_updates.py" "$R" "$F/repo/profiles/updates" "$F"/repo*/profiles/updates >/dev/null
  for w in $2; do echo "$w" >> "$R/var/lib/portage/world"; done; }
vdb() { local e=$R/var/db/pkg/$1; mkdir -p "$e"
  echo "${1%%/*}" > "$e/CATEGORY"; echo 8 > "$e/EAPI"; echo "${4:-0}" > "$e/SLOT"; echo testrepo > "$e/repository"; echo "$2" > "$e/RDEPEND"
  [ -n "$3" ] && echo "$3" > "$e/DEPEND"; return 0; }
# #850 roots again (i850, i850r) for the #854/#855 captures
mk i850 "dev-libs/p850tgt dev-libs/p850inst"; vdb dev-libs/p850tgt-1 ""; vdb dev-libs/p850inst-1 "!>=dev-libs/p850tgt-2"
mk i850r "dev-libs/p850tgt"; vdb dev-libs/p850tgt-1 ""; vdb dev-libs/p850inst-1 "!>=dev-libs/p850tgt-2"
# #856: the world's p856own-2 blocks p856kept. k856: the world keeps p856kept; k856r: it does not (a depclean removes it).
mk k856 "dev-libs/p856own dev-libs/p856kept"; vdb dev-libs/p856own-1 ""; vdb dev-libs/p856kept-1 ""
mk k856r "dev-libs/p856own"; vdb dev-libs/p856own-1 ""; vdb dev-libs/p856kept-1 ""
# the refusals: h855 (an installed holder the world keeps blocks the only version of p855only), k856n (the only version of p856solo blocks p856kept, which the world keeps)
mk h855 "dev-libs/p855only dev-libs/p855hold"; vdb dev-libs/p855hold-1 "!dev-libs/p855only"
mk k856n "dev-libs/p856solo dev-libs/p856kept"; vdb dev-libs/p856kept-1 ""
