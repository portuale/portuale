#!/bin/bash
# usage: mkroots.sh FROZEN_FIXTURES DEST ; scratch ROOTs for #838 (shapes a-e), same builders as 02.826/mkroots.sh.
# Every extra entry is: vdb CPV RDEPEND [DEPEND [SLOT]]  (EAPI 8, repo testrepo).
F=$1; D=$2
mk() { R=$D/$1; rm -rf "$R"; mkdir -p "$R"; cp -a "$F/var" "$R/var"
  find "$R/var" \( -name '*.lock' -o -name '.portage_lockfile' -o -name '.vdb*' \) -prune -exec rm -rf {} + 2>/dev/null
  python3 "$(dirname "$0")/seed_updates.py" "$R" "$F/repo/profiles/updates" "$F"/repo*/profiles/updates >/dev/null
  for w in $2; do echo "$w" >> "$R/var/lib/portage/world"; done; }
vdb() { local e=$R/var/db/pkg/$1; mkdir -p "$e"
  echo "${1%%/*}" > "$e/CATEGORY"; echo 8 > "$e/EAPI"; echo "${4:-0}" > "$e/SLOT"; echo testrepo > "$e/repository"; echo "$2" > "$e/RDEPEND"
  [ -n "$3" ] && echo "$3" > "$e/DEPEND"; return 0; }
PIN='=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42='
BIND='dev-libs/p569prov:0/5.42='
PINB='=dev-libs/p838b-1* dev-libs/p838b:0/1='
# controls (02.826 roots)
mk pull "dev-libs/p569pull"; vdb dev-libs/p573virt-1 "$PIN"
mk a10 "dev-libs/p569prov"; vdb dev-libs/p573virt-1 "$BIND"
mk a10pin "dev-libs/p569prov"; vdb dev-libs/p573virt-1 "$PIN"
# (a) a merged package's blocker needs the provider moved (!<5.44); p838blk-2 only
mk blk "dev-libs/p838blk"; vdb dev-libs/p573virt-1 "$PIN"
# (a') a blocker that needs the OLD provider (!>=5.44)
mk old "dev-libs/p569prov dev-libs/p838old"
mk oldc "dev-libs/p569prov dev-libs/p838old"; vdb dev-libs/p573virt-1 "$PIN"
# (b) USE-conditional requirement, flag on by default
mk use "dev-libs/p838use"; vdb dev-libs/p573virt-1 "$PIN"
# (c) one consumer recording two provider pins; A's move required by p569pull-2, B's by nothing
mk dual "dev-libs/p569pull dev-libs/p838b"; vdb dev-libs/p838b-1 "" "" 0/1; vdb dev-libs/p838dual-1 "$PIN $PINB"
mk dualb "dev-libs/p838b dev-libs/p569prov"; vdb dev-libs/p838b-1 "" "" 0/1; vdb dev-libs/p838dual-1 "$PIN $PINB"
mk duala "dev-libs/p569pull"; vdb dev-libs/p838b-1 "" "" 0/1; vdb dev-libs/p838dual-1 "$PIN $PINB"
# (d) tree pin refuses: consumer in the walk with a tree that pins the old provider (binding only / full pin)
mk a10w "dev-libs/p569prov dev-libs/p573virt"; vdb dev-libs/p573virt-1 "$BIND"
mk a10pw "dev-libs/p569prov dev-libs/p573virt"; vdb dev-libs/p573virt-1 "$PIN"
mk a10d "dev-libs/p569prov dev-libs/p838dual"; vdb dev-libs/p838b-1 "" "" 0/1; vdb dev-libs/p838dual-1 "$BIND $PINB"
# (a) with the consumer made a world member by hand: what the hold's second walk would see
mk blkw "dev-libs/p838blk dev-libs/p573virt"; vdb dev-libs/p573virt-1 "$PIN"
