#!/bin/sh
S=/var/tmp/p863-s0; K=$1; shift
mkdir -p $S/cfg/etc/portage; ln -sfn $S/$K/profiles/base $S/cfg/etc/portage/make.profile
export PORTAGE_CONFIGROOT=$S/cfg
export PORTAGE_REPOSITORIES="[DEFAULT]
main-repo = p863$K
[p863$K]
location = $S/$K
"
export DISTDIR=$S/distdir PORTAGE_TMPDIR=$S/tmp GENTOO_MIRRORS=http://mirror.invalid FETCHCOMMAND="/var/tmp/p863-s0/fetch.sh \${DISTDIR}/\${FILE}"
export FETCHCOMMAND RESUMECOMMAND=$FETCHCOMMAND
exec ebuild "$@"
