#!/bin/sh
# Build the S0 scratch shape: a `main` repository and an `overlay` whose
# package directory is a symlink into it, plus a disposable PORTAGE_CONFIGROOT
# and roots for Portage and portuale.
#
# Scratch only: everything is written under /var/tmp/opencode/1010-s0 and is
# recreated from scratch on every call.
#
# Usage: sh setup-1010.sh [label]
set -eu

BASE=${BASE:-/var/tmp/opencode/1010-s0}
GENTOO=${GENTOO:-/var/db/repos/gentoo}
PROFILE=${PROFILE:-$GENTOO/profiles/default/linux/amd64/23.0}
RECORD=$BASE/out/phase.txt

if [ "$(id -u)" -eq 0 ]; then
    echo "setup-1010: run as the unprivileged user, not root" >&2
    exit 1
fi
case $BASE in
    /var/tmp/opencode/1010-*) ;;
    *)
        echo "setup-1010: refusing BASE=$BASE (must be under /var/tmp/opencode/1010-*)" >&2
        exit 1
        ;;
esac
if [ ! -d "$PROFILE" ]; then
    echo "setup-1010: no profile at $PROFILE" >&2
    exit 1
fi

rm -rf "$BASE"
mkdir -p "$BASE"/{out,distfiles,root-portage,root-portuale,tmp-portage,tmp-portuale}
mkdir -p "$BASE/main/profiles" "$BASE/main/metadata" "$BASE/main/cat-b/pkg"
printf 'main\n' > "$BASE/main/profiles/repo_name"
printf 'cat-b\n' > "$BASE/main/profiles/categories"
printf 'masters = gentoo\n' > "$BASE/main/metadata/layout.conf"

mkdir -p "$BASE/overlay/profiles" "$BASE/overlay/metadata" "$BASE/overlay/cat-a"
printf 'overlay\n' > "$BASE/overlay/profiles/repo_name"
printf 'cat-a\n' > "$BASE/overlay/profiles/categories"
printf 'masters = main\n' > "$BASE/overlay/metadata/layout.conf"
ln -s ../../main/cat-b/pkg "$BASE/overlay/cat-a/pkg"

# The ebuild records the phase identity Portage/portuale computed, then
# installs one marker file into the image. The record path is absolute so a
# wrong PORTAGE_BUILDDIR cannot hide it.
cat > "$BASE/main/cat-b/pkg/pkg-1.ebuild" <<EOF
EAPI=8
DESCRIPTION="S0 symlinked package directory"
SLOT="0"
KEYWORDS="amd64"
S="\${WORKDIR}"

src_install() {
	{
		echo "CATEGORY=\$CATEGORY"
		echo "PORTAGE_BUILDDIR=\$PORTAGE_BUILDDIR"
		echo "WORKDIR=\$WORKDIR"
		echo "P=\$P"
		echo "PF=\$PF"
		echo "EBUILD=\$EBUILD"
		echo "ROOT=\$ROOT"
	} >> "$RECORD"
	dodir /usr/share/pkg-1010
	echo "marker" > "\${D}/usr/share/pkg-1010/marker"
}
EOF

mkdir -p "$BASE/cfg/etc/portage"
cat > "$BASE/cfg/etc/portage/repos.conf" <<EOF
[DEFAULT]
main-repo = gentoo

[gentoo]
location = $GENTOO

[main]
location = $BASE/main

[overlay]
location = $BASE/overlay
masters = main
EOF
ln -s "$PROFILE" "$BASE/cfg/etc/portage/make.profile"
cat > "$BASE/cfg/etc/portage/make.conf" <<EOF
ARCH="amd64"
ACCEPT_KEYWORDS="amd64"
FEATURES="-sandbox -usersandbox"
EOF

# Portage refuses an ebuild without a Manifest entry (corruption mask).
(
	cd "$BASE/main/cat-b/pkg"
	PORTAGE_CONFIGROOT="$BASE/cfg" PORTAGE_TMPDIR="$BASE/tmp-portage" \
	DISTDIR="$BASE/distfiles" FEATURES="-sandbox -usersandbox" \
		ebuild pkg-1.ebuild digest >/dev/null 2>&1
)

echo "scratch ready: $BASE"
