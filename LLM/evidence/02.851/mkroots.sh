#!/bin/bash
# usage: mkroots.sh FROZEN_FIXTURES DEST ; the #848 roots, same builders as 02.838/mkroots.sh (run that one first for the helpers).
F=$1; D=$2
mk() { R=$D/$1; rm -rf "$R"; mkdir -p "$R"; cp -a "$F/var" "$R/var"
  find "$R/var" \( -name '*.lock' -o -name '.portage_lockfile' -o -name '.vdb*' \) -prune -exec rm -rf {} + 2>/dev/null
  python3 "$(dirname "$0")/../02.838/seed_updates.py" "$R" "$F/repo/profiles/updates" "$F"/repo*/profiles/updates >/dev/null
  for w in $2; do echo "$w" >> "$R/var/lib/portage/world"; done; }
vdb() { local e=$R/var/db/pkg/$1; mkdir -p "$e"
  echo "${1%%/*}" > "$e/CATEGORY"; echo 8 > "$e/EAPI"; echo "${4:-0}" > "$e/SLOT"; echo testrepo > "$e/repository"; echo "$2" > "$e/RDEPEND"
  [ -n "$3" ] && echo "$3" > "$e/DEPEND"; return 0; }
PIN='=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42='
mk or848 "dev-libs/p848top dev-libs/p573virt"; vdb dev-libs/p573virt-1 "$PIN"
mk or848r "dev-libs/p848top"; vdb dev-libs/p573virt-1 "$PIN"
mk dp848 "dev-libs/p848dep dev-libs/p573virt"; vdb dev-libs/p573virt-1 "$PIN"
mk dpx848 "dev-libs/p848depx dev-libs/p573virt"; vdb dev-libs/p573virt-1 "$PIN"
mk dpr848 "dev-libs/p848dep"; vdb dev-libs/p573virt-1 "$PIN"
