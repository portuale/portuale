#!/bin/sh
# usage: realtree.sh DEST  (copies /etc/ssl/certs with links kept and plants one update per case)
D=$1; B=${SESTANTE:-/home/vivo/repo/PORTUALE/portuale/target/release/sestante}
rm -rf "$D"; mkdir -p "$D/etc/ssl"; cp -a /etc/ssl/certs "$D/etc/ssl/"
c=$D/etc/ssl/certs
ln -s "$(readlink $c/002c0b4f.0)" "$c/._cfg0000_002c0b4f.0"            # a equal link
ln -s "/usr/share/ca-certificates/other.crt" "$c/._cfg0000_0179095f.0"  # b link over link
echo "regular update" > "$c/._cfg0000_062cdee6.0"                       # c file over link
ln -s "/usr/share/ca-certificates/dnew.crt" "$c/._cfg0000_dnew.0"       # d link, no target
ln -s "/usr/share/ca-certificates/bundle.crt" "$c/._cfg0000_ca-certificates.crt"  # e link over file
