#!/bin/bash
# usage: mkroots852.sh FROZEN_FIXTURES DEST ; the #852 root (same builders as 02.844/mkroots.sh).
F=$1; D=$2
mk() { R=$D/$1; rm -rf "$R"; mkdir -p "$R"; cp -a "$F/var" "$R/var"
  find "$R/var" \( -name '*.lock' -o -name '.portage_lockfile' -o -name '.vdb*' \) -prune -exec rm -rf {} + 2>/dev/null
  python3 "$(dirname "$0")/../02.838/seed_updates.py" "$R" "$F/repo/profiles/updates" "$F"/repo*/profiles/updates >/dev/null
  for w in $2; do echo "$w" >> "$R/var/lib/portage/world"; done; }
vdb() { local e=$R/var/db/pkg/$1; mkdir -p "$e"
  echo "${1%%/*}" > "$e/CATEGORY"; echo 8 > "$e/EAPI"; echo "${4:-0}" > "$e/SLOT"; echo testrepo > "$e/repository"; echo "$2" > "$e/RDEPEND"
  [ -n "$3" ] && echo "$3" > "$e/DEPEND"; return 0; }
PIN='=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42='
# b44w with a second installed consumer of the provider, kept by the world as well
mk m852 "dev-libs/p844blk dev-libs/p573virt dev-libs/p852c"; vdb dev-libs/p573virt-1 "$PIN"; vdb dev-libs/p852c-1 "$PIN"
# #850: the installed p850inst-1 records a blocker on p850tgt-2, which the world's upgrade of p850tgt plans.
# i850: p850inst is in the world (a depclean keeps it); i850r: it is not (a depclean removes it).
mk i850 "dev-libs/p850tgt dev-libs/p850inst"; vdb dev-libs/p850tgt-1 ""; vdb dev-libs/p850inst-1 "!>=dev-libs/p850tgt-2"
mk i850r "dev-libs/p850tgt"; vdb dev-libs/p850tgt-1 ""; vdb dev-libs/p850inst-1 "!>=dev-libs/p850tgt-2"
