#!/bin/sh
# #1021 S0: what `mrg --pretend --remote-*` prints today, next to the real
# remote run on the same scenario. Mirrors remote/tests/client_binary.rs
# `s8_pretend_installs_nothing` (local transport, one client tree).
# Usage: capture.sh <outdir>   (run from the repo root, after cargo build --release)
set -u
OUT=$1; mkdir -p "$OUT"
REPO=$(pwd); FIX=$(cd fixtures && pwd -P); BIN=$REPO/target/release/portuale
BASE=$(mktemp -d /tmp/p1021.XXXXXX)
mkdir -p "$BASE/root" "$BASE/bin" "$BASE/binhost/dev-libs" "$BASE/clientetc/etc"
cp -a "$FIX/var" "$BASE/root/var"
cp "$FIX/pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2" "$BASE/binhost/dev-libs/"
F=$BASE/binhost/dev-libs/binpkgrmpkg-1.0.tbz2
SIZE=$(stat -c %s "$F"); MD5=$(md5sum "$F" | cut -d" " -f1); SHA1=$(sha1sum "$F" | cut -d" " -f1)
printf 'TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 1\n\nBUILD_ID: 1\nCPV: dev-libs/binpkgrmpkg-1.0\nDEFINED_PHASES: -\nEAPI: 8\nKEYWORDS: amd64\nPATH: dev-libs/binpkgrmpkg-1.0.tbz2\nREPO: testrepo\nSIZE: %s\nMD5: %s\nSHA1: %s\nSLOT: 0\nUSE:\n' "$SIZE" "$MD5" "$SHA1" > "$BASE/binhost/Packages"
cp -a "$FIX/etc/portage" "$BASE/clientetc/etc/portage"
rm -f "$BASE/clientetc/etc/portage/make.profile"
ln -s "$FIX/repo/profiles/default" "$BASE/clientetc/etc/portage/make.profile"
printf '[tmpbinhost]\nsync-uri = file://%s\npriority = 1\nverify-signature = false\nlocation = %s\n' "$BASE/binhost" "$BASE/binhostcache" > "$BASE/clientetc/etc/portage/binrepos.conf"
for f in "$BASE"/clientetc/etc/portage/repos.conf/*; do
  [ -f "$f" ] && sed -i -E "s#^(location *= *)([^/][^ ]*)#\1$FIX/\2#" "$f"
done
mkdir -p "$BASE/serveretc/etc"
cp -a "$BASE/clientetc/etc/portage" "$BASE/serveretc/etc/portage"
rm -f "$BASE/serveretc/etc/portage/binrepos.conf"
GBO=--getbinpkgonly
run() { # name atom [extra args...]; env CFG = server config root, GBO = binary-only flag
  name=$1; atom=$2; shift 2
  rm -rf "$BASE/work" "$BASE/pt" "$BASE/bin" "$BASE/binhostcache" "$BASE/root"; mkdir -p "$BASE/bin" "$BASE/root"; cp -a "$FIX/var" "$BASE/root/var"; touch "$BASE/stamp"
  env -i PATH="$PATH" HOME="$HOME" PORTAGE_CONFIGROOT="${CFG:-$BASE/clientetc}" ROOT="$BASE/root" \
    PORTAGE_RUNNING_ROOT="$BASE/root" DISTDIR="$FIX/distfiles" PORTAGE_TMPDIR="$BASE/pt" FEATURES=sandbox \
    "$BIN" mrg "$@" $GBO --remote-hostname localtest --remote-transport local \
      --remote-root "$BASE/root" --remote-workdir "$BASE/work" \
      --remote-etc-portage "server:$BASE/clientetc" --remote-portuale-dir "$BASE/bin" "$atom" \
      </dev/null >"$OUT/$name.stdout" 2>"$OUT/$name.stderr"
  echo "rc=$?" > "$OUT/$name.rc"
  ls -A "$BASE/bin" | sort > "$OUT/$name.client-bin.txt"
  find "$BASE/root" -newer "$BASE/stamp" -type f 2>/dev/null | sed "s#$BASE/##" | sort > "$OUT/$name.root-touched.txt"
}
run A-pretend-binary   dev-libs/binpkgrmpkg --pretend
run B-real-binary      dev-libs/binpkgrmpkg
run C-pretend-source   dev-libs/abk0a       --pretend
run D-real-source      dev-libs/abk0a
GBO= run E-pretend-source-no-gbo dev-libs/abk0a --pretend
GBO= run F-real-source-no-gbo    dev-libs/abk0a
CFG="$BASE/serveretc" run G-pretend-server-cfg dev-libs/binpkgrmpkg --pretend
CFG="$BASE/serveretc" run H-real-server-cfg    dev-libs/binpkgrmpkg
{ echo "build: $(git rev-parse --short HEAD) binary mtime: $(stat -c %y "$BIN")"; echo "fixtures: $FIX"; } > "$OUT/provenance.txt"
rm -rf "$BASE"
