//! Reading and writing the eix index file (format version 39).
//!
//! The layout is the one described in eix's `eix-db.txt`: a header, then
//! categories holding packages holding versions, with repeated strings
//! stored once in hash tables of the header.

use std::collections::HashMap;

/// The only format version this module reads and writes.
pub const VERSION: u64 = 39;
const MAGIC: &[u8] = b"eix\n";

/// Header bit: dependencies are stored.
pub const SAVE_DEPS: u64 = 0x01;
/// Header bit: `REQUIRED_USE` is stored.
pub const SAVE_REQUIRED_USE: u64 = 0x02;
/// Header bit: `SRC_URI` is stored.
pub const SAVE_SRC_URI: u64 = 0x04;

/// One version of a package.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Version {
    pub eapi: String,
    /// Mask bits of the current architecture (package.mask, profile, system, world).
    pub mask: u8,
    /// `PROPERTIES` bits: interactive, live, virtual.
    pub properties: u8,
    /// `RESTRICT` bits.
    pub restrict: u64,
    pub keywords: String,
    /// The version split into typed parts, e.g. `(9, "2")`.
    pub parts: Vec<(u8, String)>,
    /// The slot; `0` is stored as empty and read back as `0`.
    pub slot: String,
    /// Index into the header's overlays.
    pub overlay: u64,
    pub iuse: String,
    pub required_use: String,
    /// DEPEND, RDEPEND, PDEPEND, BDEPEND, IDEPEND.
    pub deps: [String; 5],
    pub src_uri: String,
}

impl Version {
    /// The version string rebuilt from the parts.
    pub fn string(&self) -> String {
        parts_string(&self.parts)
    }
}

/// One package with all its versions, oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Package {
    pub name: String,
    pub description: String,
    pub homepage: String,
    pub licenses: String,
    pub versions: Vec<Version>,
}

/// One category.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Category {
    pub name: String,
    pub packages: Vec<Package>,
}

/// A whole index file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Db {
    /// `(path, label)` of each repository; index 0 is the main one.
    pub overlays: Vec<(String, String)>,
    pub world_sets: Vec<String>,
    /// Which optional fields the versions carry.
    pub saved: u64,
    pub categories: Vec<Category>,
}

/// The prefix each part type puts in front of its value.
fn prefix(t: u8) -> &'static str {
    match t {
        1 => "_alpha",
        2 => "_beta",
        3 => "_pre",
        4 => "_rc",
        5 => "-r",
        6 | 9 => ".",
        7 => "_p",
        _ => "",
    }
}

/// The version string for typed parts.
pub fn parts_string(parts: &[(u8, String)]) -> String {
    parts
        .iter()
        .map(|(t, v)| format!("{}{v}", prefix(*t)))
        .collect()
}

/// Splits a version string into typed parts.
pub fn split_version(v: &str) -> Vec<(u8, String)> {
    let b = v.as_bytes();
    let mut parts = Vec::new();
    let digits = |from: usize| from + b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut pos = digits(0);
    if pos == 0 {
        return vec![(0, v.to_string())];
    }
    parts.push((10, v[..pos].to_string()));
    while pos < b.len() && b[pos] == b'.' {
        let end = digits(pos + 1);
        if end == pos + 1 {
            break;
        }
        parts.push((9, v[pos + 1..end].to_string()));
        pos = end;
    }
    if pos < b.len() && b[pos].is_ascii_lowercase() {
        parts.push((8, v[pos..=pos].to_string()));
        pos += 1;
    }
    while pos < b.len() && b[pos] == b'_' {
        let rest = &v[pos + 1..];
        let Some((t, name)) = [("alpha", 1), ("beta", 2), ("pre", 3), ("rc", 4), ("p", 7)]
            .into_iter()
            .find(|(n, _)| rest.starts_with(n))
            .map(|(n, t)| (t, n))
        else {
            break;
        };
        let start = pos + 1 + name.len();
        let end = digits(start);
        parts.push((t, v[start..end].to_string()));
        pos = end;
    }
    if v[pos..].starts_with("-r") {
        let end = digits(pos + 2);
        parts.push((5, v[pos + 2..end].to_string()));
        pos = end;
        while pos < b.len() && b[pos] == b'.' {
            let end = digits(pos + 1);
            if end == pos + 1 {
                break;
            }
            parts.push((6, v[pos + 1..end].to_string()));
            pos = end;
        }
    }
    if pos < b.len() {
        parts.push((0, v[pos..].to_string()));
    }
    parts
}

// ---- reading ----

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8, String> {
        let v = *self.b.get(self.at).ok_or("unexpected end of file")?;
        self.at += 1;
        Ok(v)
    }

    fn number(&mut self) -> Result<u64, String> {
        let mut markers = 0usize;
        let mut first = self.byte()?;
        while first == 0xFF {
            markers += 1;
            first = self.byte()?;
        }
        // After markers, a leading 0x00 stands for a leading 0xFF of the value.
        let (mut v, rest) = if markers > 0 && first == 0 {
            (0xFF_u64, markers - 1)
        } else {
            (u64::from(first), markers)
        };
        for _ in 0..rest {
            v = v.checked_mul(256).ok_or("number too large")? + u64::from(self.byte()?);
        }
        Ok(v)
    }

    fn raw(&mut self, len: usize) -> Result<&[u8], String> {
        let s = self
            .b
            .get(self.at..self.at + len)
            .ok_or("unexpected end of file")?;
        self.at += len;
        Ok(s)
    }

    fn string(&mut self) -> Result<String, String> {
        let n = usize::try_from(self.number()?).map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(self.raw(n)?).into_owned())
    }

    fn hash(&mut self) -> Result<Vec<String>, String> {
        let n = self.number()?;
        (0..n).map(|_| self.string()).collect()
    }

    fn hashed(&mut self, h: &[String]) -> Result<String, String> {
        let i = usize::try_from(self.number()?).map_err(|e| e.to_string())?;
        h.get(i).cloned().ok_or_else(|| "bad hash index".into())
    }

    fn words(&mut self, h: &[String]) -> Result<String, String> {
        let n = self.number()?;
        let w: Result<Vec<String>, String> = (0..n).map(|_| self.hashed(h)).collect();
        Ok(w?.join(" "))
    }
}

struct Hashes {
    eapi: Vec<String>,
    license: Vec<String>,
    keywords: Vec<String>,
    useflags: Vec<String>,
    slot: Vec<String>,
    depend: Vec<String>,
}

/// Parses an index file.
///
/// # Errors
/// The bytes are not a version-39 eix database.
pub fn read(bytes: &[u8]) -> Result<Db, String> {
    let mut r = Reader { b: bytes, at: 0 };
    if r.raw(4).ok() != Some(MAGIC) {
        return Err("not an eix database (bad magic)".into());
    }
    let version = r.number()?;
    if version != VERSION {
        return Err(format!(
            "eix database format version {version} is not supported (only {VERSION})"
        ));
    }
    let ncat = r.number()?;
    let mut db = Db::default();
    for _ in 0..r.number()? {
        let path = r.string()?;
        let label = r.string()?;
        db.overlays.push((path, label));
    }
    let mut h = Hashes {
        eapi: r.hash()?,
        license: r.hash()?,
        keywords: r.hash()?,
        useflags: r.hash()?,
        slot: r.hash()?,
        depend: Vec::new(),
    };
    for _ in 0..r.number()? {
        db.world_sets.push(r.string()?);
    }
    db.saved = r.number()?;
    if db.saved & SAVE_DEPS != 0 {
        r.number()?;
        h.depend = r.hash()?;
    }
    for _ in 0..ncat {
        let mut cat = Category {
            name: r.string()?,
            packages: Vec::new(),
        };
        for _ in 0..r.number()? {
            cat.packages.push(read_package(&mut r, &h, db.saved)?);
        }
        db.categories.push(cat);
    }
    if r.at != bytes.len() {
        return Err("trailing bytes after the last category".into());
    }
    Ok(db)
}

fn read_package(r: &mut Reader, h: &Hashes, saved: u64) -> Result<Package, String> {
    let _next = r.number()?;
    let mut p = Package {
        name: r.string()?,
        description: r.string()?,
        homepage: r.string()?,
        licenses: r.hashed(&h.license)?,
        versions: Vec::new(),
    };
    for _ in 0..r.number()? {
        let mut v = Version {
            eapi: r.hashed(&h.eapi)?,
            mask: r.byte()?,
            properties: r.byte()?,
            restrict: r.number()?,
            keywords: r.words(&h.keywords)?,
            ..Version::default()
        };
        for _ in 0..r.number()? {
            let n = r.number()?;
            let len = usize::try_from(n >> 5).map_err(|e| e.to_string())?;
            let kind = (n & 31) as u8;
            let val = String::from_utf8_lossy(r.raw(len)?).into_owned();
            v.parts.push((kind, val));
        }
        v.slot = r.hashed(&h.slot)?;
        if v.slot.is_empty() {
            v.slot = "0".into();
        }
        v.overlay = r.number()?;
        v.iuse = r.words(&h.useflags)?;
        if saved & SAVE_REQUIRED_USE != 0 {
            v.required_use = r.words(&h.useflags)?;
        }
        if saved & SAVE_DEPS != 0 {
            r.number()?;
            for d in &mut v.deps {
                *d = r.words(&h.depend)?;
            }
        }
        if saved & SAVE_SRC_URI != 0 {
            v.src_uri = r.string()?;
        }
        p.versions.push(v);
    }
    Ok(p)
}

// ---- writing ----

fn put_number(out: &mut Vec<u8>, n: u64) {
    let bytes = n.to_be_bytes();
    let skip = bytes.iter().take_while(|b| **b == 0).count().min(7);
    let sig = &bytes[skip..];
    if sig[0] == 0xFF {
        out.extend(std::iter::repeat_n(0xFF, sig.len()));
        out.push(0);
        out.extend(&sig[1..]);
    } else if sig.len() == 1 {
        out.push(sig[0]);
    } else {
        out.extend(std::iter::repeat_n(0xFF, sig.len() - 1));
        out.extend(sig);
    }
}

fn put_string(out: &mut Vec<u8>, s: &str) {
    put_number(out, s.len() as u64);
    out.extend(s.as_bytes());
}

/// A table of distinct strings in order of first use.
#[derive(Default)]
struct Table {
    items: Vec<String>,
    index: HashMap<String, u64>,
}

impl Table {
    fn id(&mut self, s: &str) -> u64 {
        if let Some(i) = self.index.get(s) {
            return *i;
        }
        let i = self.items.len() as u64;
        self.items.push(s.to_string());
        self.index.insert(s.to_string(), i);
        i
    }

    fn put(&self, out: &mut Vec<u8>) {
        put_number(out, self.items.len() as u64);
        for s in &self.items {
            put_string(out, s);
        }
    }
}

fn put_words(out: &mut Vec<u8>, t: &mut Table, s: &str) {
    let w: Vec<&str> = s.split_whitespace().collect();
    put_number(out, w.len() as u64);
    for x in w {
        let i = t.id(x);
        put_number(out, i);
    }
}

/// Serializes a database.
pub fn write(db: &Db) -> Vec<u8> {
    let mut eapi = Table::default();
    let mut lic = Table::default();
    let mut kw = Table::default();
    let mut uf = Table::default();
    let mut slot = Table::default();
    let mut dep = Table::default();
    let mut body = Vec::new();
    for cat in &db.categories {
        put_string(&mut body, &cat.name);
        put_number(&mut body, cat.packages.len() as u64);
        for p in &cat.packages {
            let mut pk = Vec::new();
            put_string(&mut pk, &p.name);
            put_string(&mut pk, &p.description);
            put_string(&mut pk, &p.homepage);
            let l = lic.id(&p.licenses);
            put_number(&mut pk, l);
            put_number(&mut pk, p.versions.len() as u64);
            for v in &p.versions {
                let e = eapi.id(&v.eapi);
                put_number(&mut pk, e);
                pk.push(v.mask);
                pk.push(v.properties);
                put_number(&mut pk, v.restrict);
                put_words(&mut pk, &mut kw, &v.keywords);
                put_number(&mut pk, v.parts.len() as u64);
                for (t, s) in &v.parts {
                    put_number(&mut pk, ((s.len() as u64) << 5) | u64::from(*t));
                    pk.extend(s.as_bytes());
                }
                let sl = slot.id(if v.slot == "0" { "" } else { &v.slot });
                put_number(&mut pk, sl);
                put_number(&mut pk, v.overlay);
                put_words(&mut pk, &mut uf, &v.iuse);
                if db.saved & SAVE_REQUIRED_USE != 0 {
                    put_words(&mut pk, &mut uf, &v.required_use);
                }
                if db.saved & SAVE_DEPS != 0 {
                    let mut d = Vec::new();
                    for x in &v.deps {
                        put_words(&mut d, &mut dep, x);
                    }
                    put_number(&mut pk, d.len() as u64);
                    pk.extend(d);
                }
                if db.saved & SAVE_SRC_URI != 0 {
                    put_string(&mut pk, &v.src_uri);
                }
            }
            put_number(&mut body, pk.len() as u64);
            body.extend(pk);
        }
    }
    let mut out = MAGIC.to_vec();
    put_number(&mut out, VERSION);
    put_number(&mut out, db.categories.len() as u64);
    put_number(&mut out, db.overlays.len() as u64);
    for (path, label) in &db.overlays {
        put_string(&mut out, path);
        put_string(&mut out, label);
    }
    for t in [&eapi, &lic, &kw, &uf, &slot] {
        t.put(&mut out);
    }
    put_number(&mut out, db.world_sets.len() as u64);
    for s in &db.world_sets {
        put_string(&mut out, s);
    }
    put_number(&mut out, db.saved);
    if db.saved & SAVE_DEPS != 0 {
        let mut d = Vec::new();
        dep.put(&mut d);
        put_number(&mut out, d.len() as u64);
        out.extend(d);
    }
    out.extend(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(n: u64) -> Vec<u8> {
        let mut v = Vec::new();
        put_number(&mut v, n);
        v
    }

    #[test]
    fn numbers_match_the_documented_examples() {
        assert_eq!(num(0xFE), [0xFE]);
        assert_eq!(num(0xFF), [0xFF, 0x00]);
        assert_eq!(num(0x0100), [0xFF, 0x01, 0x00]);
        assert_eq!(num(0x01FF), [0xFF, 0x01, 0xFF]);
        assert_eq!(num(0xFEFF), [0xFF, 0xFE, 0xFF]);
        assert_eq!(num(0xFF00), [0xFF, 0xFF, 0x00, 0x00]);
        assert_eq!(num(0xFF01), [0xFF, 0xFF, 0x00, 0x01]);
        assert_eq!(num(0x010000), [0xFF, 0xFF, 0x01, 0x00, 0x00]);
        assert_eq!(num(0xABCDEF), [0xFF, 0xFF, 0xAB, 0xCD, 0xEF]);
        assert_eq!(num(0xFFABCD), [0xFF, 0xFF, 0xFF, 0x00, 0xAB, 0xCD]);
        assert_eq!(num(0x01ABCDEF), [0xFF, 0xFF, 0xFF, 0x01, 0xAB, 0xCD, 0xEF]);
        for n in [
            0u64,
            1,
            254,
            255,
            256,
            65535,
            65536,
            0xFF_FFFF,
            0xFFAB_CDEF,
            u64::MAX,
        ] {
            let b = num(n);
            let mut r = Reader { b: &b, at: 0 };
            assert_eq!(r.number().unwrap(), n, "{n:#x}");
            assert_eq!(r.at, b.len());
        }
    }

    #[test]
    fn versions_split_and_rejoin() {
        let v = "1.2c_pre12_alpha-r01.01-foo";
        let p = split_version(v);
        assert_eq!(p[0], (10, "1".into()));
        assert_eq!(p[2], (8, "c".into()));
        assert_eq!(p.last().unwrap(), &(0, "-foo".into()));
        assert_eq!(parts_string(&p), v);
        for v in [
            "5.2_p37-r5",
            "9999",
            "0",
            "2.05b_p13",
            "1.0_rc1-r2",
            "20250101",
        ] {
            assert_eq!(parts_string(&split_version(v)), v);
        }
    }

    #[test]
    fn a_database_survives_a_round_trip() {
        let ver = |s: &str| Version {
            eapi: "8".into(),
            keywords: "amd64 ~arm".into(),
            parts: split_version(s),
            slot: "0".into(),
            iuse: "a +b".into(),
            deps: [
                "x/y".into(),
                "x/z".into(),
                String::new(),
                String::new(),
                String::new(),
            ],
            ..Version::default()
        };
        let db = Db {
            overlays: vec![("/r".into(), "gentoo".into())],
            saved: SAVE_DEPS | SAVE_REQUIRED_USE | SAVE_SRC_URI,
            categories: vec![Category {
                name: "app-misc".into(),
                packages: vec![Package {
                    name: "foo".into(),
                    description: "d".into(),
                    homepage: "h".into(),
                    licenses: "GPL-2".into(),
                    versions: vec![ver("1.0"), ver("1.1-r1")],
                }],
            }],
            ..Db::default()
        };
        assert_eq!(read(&write(&db)).unwrap(), db);
    }

    /// The host's own database, when there is one, reads and survives a round trip.
    #[test]
    fn the_host_database_reads_when_present() {
        let Ok(bytes) = std::fs::read("/var/cache/eix/portage.eix") else {
            return;
        };
        let Ok(db) = read(&bytes) else {
            panic!("host database does not read");
        };
        assert!(!db.categories.is_empty());
        for c in &db.categories {
            for p in &c.packages {
                for v in &p.versions {
                    assert_eq!(
                        split_version(&v.string()),
                        v.parts,
                        "{}/{} {}",
                        c.name,
                        p.name,
                        v.string()
                    );
                }
            }
        }
        assert_eq!(read(&write(&db)).unwrap(), db);
    }
}
