set -x
emerge --nodeps --oneshot sys-devel/crossdev >/out/emerge-crossdev.log 2>&1
sha256sum /usr/sbin/crossdev > /out/crossdev.sha256
mkdir -p /var/db/repos/crossdev/{metadata,profiles}
echo crossdev > /var/db/repos/crossdev/profiles/repo_name
printf 'masters = gentoo\nthin-manifests = true\n' > /var/db/repos/crossdev/metadata/layout.conf
mkdir -p /etc/portage/repos.conf
printf '[crossdev]\nlocation = /var/db/repos/crossdev\npriority = 10\nmasters = gentoo\nauto-sync = no\n' > /etc/portage/repos.conf/crossdev.conf
crossdev --init-target -t riscv64-unknown-linux-gnu > /out/init-target.log 2>&1; echo "rc=$?" >> /out/init-target.log
cd /etc/portage
find package.env env package.* make.conf -type f 2>/dev/null | sort > /out/etc-portage-files.txt
cp -a /etc/portage /out/etc-portage-after
cp -a /var/db/repos/crossdev /out/overlay-after
