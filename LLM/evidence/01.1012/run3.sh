set -x
emerge --nodeps --oneshot sys-devel/crossdev >/dev/null 2>&1
mkdir -p /var/db/repos/crossdev/{metadata,profiles}
echo crossdev > /var/db/repos/crossdev/profiles/repo_name
printf 'masters = gentoo\nthin-manifests = true\n' > /var/db/repos/crossdev/metadata/layout.conf
mkdir -p /etc/portage/repos.conf
printf '[crossdev]\nlocation = /var/db/repos/crossdev\npriority = 10\nmasters = gentoo\nauto-sync = no\n' > /etc/portage/repos.conf/crossdev.conf
crossdev --init-target -t riscv64-unknown-linux-gnu >/dev/null 2>&1
P=/var/db/repos/probe
mkdir -p $P/metadata $P/profiles
echo probe > $P/profiles/repo_name
echo cross-riscv64-unknown-linux-gnu > $P/profiles/categories
printf 'masters = gentoo\nthin-manifests = true\n' > $P/metadata/layout.conf
printf '[probe]\nlocation = /var/db/repos/probe\npriority = 100\nmasters = gentoo\nauto-sync = no\n' > /etc/portage/repos.conf/probe.conf
for pn in binutils glibc; do
d=$P/cross-riscv64-unknown-linux-gnu/$pn; mkdir -p $d
cat > $d/$pn-1.ebuild <<EOE
EAPI=8
DESCRIPTION="env probe"
SLOT="0"
KEYWORDS="~riscv"
S="\${WORKDIR}"
pkg_setup() {
	{
		for v in CHOST CTARGET CHOST_lp64d CTARGET_lp64d ABI TARGET_ABI MULTILIB_ABIS DEFAULT_ABI ESYSROOT SYSROOT ROOT EPREFIX SYMLINK_LIB COLLISION_IGNORE CATEGORY PN TARGET_MULTILIB_ABIS TARGET_DEFAULT_ABI CHOST_amd64 CHOST_default CTARGET_default LIBDIR_lp64d CFLAGS_lp64d; do
			printf '%s=<%s>\n' "\$v" "\${!v-<UNSET>}"
		done
	} > /out/probe-\${PN}.txt
}
src_install() { :; }
EOE
done
emerge --oneshot --nodeps =cross-riscv64-unknown-linux-gnu/binutils-1 =cross-riscv64-unknown-linux-gnu/glibc-1 > /out/probe-emerge.log 2>&1; echo rc=$? >> /out/probe-emerge.log
cp -a $P /out/probe-repo
