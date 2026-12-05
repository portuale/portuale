EAPI=8
DESCRIPTION="probe for export += and root variables"
SLOT="0"
KEYWORDS="~amd64"
IUSE=""
S="${WORKDIR}"

src_compile() {
	X="-O3 -pipe"
	export X+=" -Wno-foo"
	{
		printf 'X=[%s]\n' "$X"
		printf 'SYSROOT=[%s]\n' "$SYSROOT"
		printf 'ESYSROOT=[%s]\n' "$ESYSROOT"
		printf 'CATEGORY=[%s]\n' "$CATEGORY"
		printf 'CHOST=[%s]\n' "$CHOST"
		printf 'ROOT=[%s]\n' "$ROOT"
		printf 'EROOT=[%s]\n' "$EROOT"
	} > /var/tmp/opencode/880-s0/probe-native.out
	[[ $X == "-O3 -pipe -Wno-foo" ]] || die "export+= lost the prior value: X=[$X]"
}
