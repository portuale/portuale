#!/bin/sh
# usage: mkroot.sh ROOT   (builds the five-pair scratch tree of plan 09.1017 task 1)
R=$1
P=${2:-}
rm -rf "$R"
mkdir -p "$R/etc/ssl/certs" "$R/usr/share/ca-certificates" "$R/etc/portage"
c=$R/etc/ssl/certs
echo CA-a >"$R/usr/share/ca-certificates/a.crt"
echo CA-b >"$R/usr/share/ca-certificates/b.crt"
echo CA-c >"$R/usr/share/ca-certificates/c.crt"
echo CA-e >"$R/usr/share/ca-certificates/e.crt"
echo CA-new >"$R/usr/share/ca-certificates/new.crt"
# target links
ln -s "$P"/usr/share/ca-certificates/a.crt "$c/a.pem"
ln -s "$P"/usr/share/ca-certificates/b.crt "$c/b.pem"
ln -s "$P"/usr/share/ca-certificates/c.crt "$c/c.pem"
echo "regular e" >"$c/e.pem"
# a: equal link
ln -s "$P"/usr/share/ca-certificates/a.crt "$c/._cfg0000_a.pem"
# b: link over link, different text
ln -s "$P"/usr/share/ca-certificates/new.crt "$c/._cfg0000_b.pem"
# c: regular update over a target link
echo "regular update c" >"$c/._cfg0000_c.pem"
# d: link, no current target
ln -s "$P"/usr/share/ca-certificates/new.crt "$c/._cfg0000_d.pem"
# e: link over a regular file
ln -s "$P"/usr/share/ca-certificates/e.crt "$c/._cfg0000_e.pem"
