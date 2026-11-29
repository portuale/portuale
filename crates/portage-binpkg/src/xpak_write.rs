//! Writing the xpak segment and the `.tbz2` that carries it.

/// The `XPAKPACK ... XPAKSTOP` segment for `members` (name, value), in the
/// order given.
// Portage: lib/portage/xpak.py, xpak_mem.
pub fn xpak_segment<N: AsRef<[u8]>, V: AsRef<[u8]>>(members: &[(N, V)]) -> Vec<u8> {
    let be = |n: usize| (n as u32).to_be_bytes();
    let mut index = Vec::new();
    let mut data = Vec::new();
    for (name, value) in members {
        let (name, value) = (name.as_ref(), value.as_ref());
        index.extend_from_slice(&be(name.len()));
        index.extend_from_slice(name);
        index.extend_from_slice(&be(data.len()));
        index.extend_from_slice(&be(value.len()));
        data.extend_from_slice(value);
    }
    let mut out = Vec::with_capacity(index.len() + data.len() + 24);
    out.extend_from_slice(b"XPAKPACK");
    out.extend_from_slice(&be(index.len()));
    out.extend_from_slice(&be(data.len()));
    out.extend_from_slice(&index);
    out.extend_from_slice(&data);
    out.extend_from_slice(b"XPAKSTOP");
    out
}

/// A `.tbz2`: the tarball, the xpak segment, its length and `STOP`.
// Portage: lib/portage/xpak.py, tbz2.recompose_mem.
pub fn join_tbz2(tarbz2: &[u8], xpak: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(tarbz2.len() + xpak.len() + 8);
    out.extend_from_slice(tarbz2);
    out.extend_from_slice(xpak);
    out.extend_from_slice(&(xpak.len() as u32).to_be_bytes());
    out.extend_from_slice(b"STOP");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_reads_back() {
        let seg = xpak_segment(&[("SLOT", "0\n"), ("EAPI", "8\n")]);
        let got = crate::parse_xpak_members(&seg).unwrap();
        assert_eq!(
            got,
            vec![
                ("SLOT".to_string(), &b"0\n"[..]),
                ("EAPI".to_string(), &b"8\n"[..])
            ]
        );
    }

    #[test]
    fn tbz2_tail_is_length_and_stop() {
        let t = join_tbz2(b"TAR", &xpak_segment(&[("A", "b")]));
        assert!(t.starts_with(b"TAR"));
        assert!(t.ends_with(b"STOP"));
    }
}
