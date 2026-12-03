EAPI=8
DESCRIPTION="S0 probe: pkg_pretend runs before the GLEP 74 tree check"
SLOT="0"
KEYWORDS="amd64"
S="${WORKDIR}"

pkg_pretend() {
	printf 'PRETEND-RAN\n' > "${PRETEND_MARKER}" || die "cannot write ${PRETEND_MARKER}"
	einfo "PRETEND-RAN"
}

src_install() {
	echo hello > "${T}/hello.txt" || die
	insinto /usr/share/${PN}
	doins "${T}/hello.txt"
}
# S0 tamper: this comment was appended after the Manifest was written
