#!/bin/bash
# usage: mkroots2.sh ROOTS_DIR ; adds a826only and a826mix next to the 02.826 roots (copies of pull / mix).
D=$1
rm -rf $D/a826only; cp -a $D/pull $D/a826only
echo dev-libs/p826only >> $D/a826only/var/lib/portage/world
sed -i '/^dev-libs\/p569pull$/d' $D/a826only/var/lib/portage/world
rm -rf $D/a826mix; cp -a $D/mix $D/a826mix
