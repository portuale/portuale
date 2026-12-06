//! `gemato create` and `gemato update`.

use std::io::Write;
use std::path::Path;

use super::create::{self, Config, Profile};
use crate::applets::args;
use crate::common::{Common, Output};
use crate::json;

const KNOWN: &[&str] = &[
    "H",
    "p",
    "s",
    "S",
    "k",
    "c",
    "C",
    "f",
    "t",
    "i",
    "j",
    "x",
    "q",
    "debug",
    "K",
    "proxy",
    "timeout",
    "require-secure-hashes",
    "no-require-secure-hashes",
    "h",
    "help",
];

/// Runs `create` (`update` false) or `update`: 0 written, 2 usage or I/O.
pub fn run(
    common: &Common,
    update: bool,
    rest: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let word = if update { "update" } else { "create" };
    let p = match args::parse(
        rest,
        &[
            "H",
            "p",
            "k",
            "c",
            "C",
            "j",
            "K",
            "keyserver",
            "proxy",
            "timeout",
        ],
    ) {
        Ok(p) => p,
        Err(e) => return super::fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{}", super::USAGE);
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return super::fail(err, &format!("{bad} is not an option of {word}"));
    }
    if let Some(v) = p.value(&["timeout"])
        && let Err(e) = super::refresh::timeout_arg(v)
    {
        return super::fail(err, &e);
    }
    let cfg = match config(&p, update) {
        Ok(c) => c,
        Err(e) => return super::fail(err, &format!("{word}: {e}")),
    };
    let paths = if p.pos.is_empty() {
        vec![".".to_string()]
    } else {
        p.pos.clone()
    };
    for path in &paths {
        if update && let Some(above) = manifest_above(Path::new(path)) {
            return super::fail(
                err,
                &format!(
                    "{path}: lies below the top-level Manifest in {}; run update there",
                    above.display()
                ),
            );
        }
    }
    for path in &paths {
        let s = match create::run(Path::new(path), &cfg) {
            Ok(s) => s,
            Err(e) => return super::fail(err, &format!("{path}: {e}")),
        };
        for w in &s.warnings {
            let _ = writeln!(err, "gemato: {path}: warning: {w}");
        }
        if common.output == Output::Json {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("path", json::string(path)),
                    ("manifests_written", s.written.len().to_string()),
                    ("manifests_unchanged", s.unchanged.to_string()),
                    ("files_hashed", s.hashed.to_string()),
                    ("files_reused", s.reused.to_string()),
                ])
            );
        } else if !p.has(&["q"]) {
            let _ = writeln!(
                out,
                "{path}: {} Manifests written, {} unchanged, {} files hashed, {} reused",
                s.written.len(),
                s.unchanged,
                s.hashed,
                s.reused
            );
        }
    }
    0
}

/// The highest ancestor directory of `path` that holds a `Manifest`.
fn manifest_above(path: &Path) -> Option<std::path::PathBuf> {
    let abs = std::fs::canonicalize(path).ok()?;
    abs.ancestors()
        .skip(1)
        .filter(|d| d.join("Manifest").is_file())
        .last()
        .map(Path::to_path_buf)
}

fn config(p: &args::Parsed, update: bool) -> Result<Config, String> {
    let profile = p
        .value(&["p"])
        .map(Profile::parse)
        .transpose()?
        .unwrap_or(Profile::Default);
    if let Some(v) = p.value(&["j"]) {
        let jobs: i64 = v
            .parse()
            .map_err(|_| format!("argument -j/--jobs: invalid int value: '{v}'"))?;
        if jobs < 1 {
            return Err("--jobs must be positive".into());
        }
    }
    let hashes = match p.value(&["H"]) {
        Some(spec) => super::hash_names(spec)?,
        None => super::hash_names(
            profile
                .implied_hashes()
                .ok_or("--hashes must be specified if not implied by --profile")?,
        )?,
    };
    if p.has(&["i"]) && !update {
        return Err("-i is an option of update".into());
    }
    if p.has(&["s"]) && p.has(&["S"]) {
        return Err("-s and -S exclude each other".into());
    }
    let format = match p.value(&["C"]) {
        Some(f) => create::Compression::parse(f)?,
        None => create::Compression::Gz,
    };
    let sign = if p.has(&["s"]) {
        create::Sign::With(p.value(&["k"]).map(str::to_string))
    } else if p.has(&["S"]) {
        create::Sign::Drop
    } else {
        create::Sign::Keep
    };
    let secure = if p.has(&["no-require-secure-hashes"]) {
        false
    } else {
        p.has(&["require-secure-hashes"]) || matches!(sign, create::Sign::With(_))
    };
    create::check_hashes(&hashes, secure)?;
    let compress_at = match p.value(&["c"]) {
        Some(n) => Some(
            n.parse::<u64>()
                .map_err(|_| format!("bad size {n} for -c"))?,
        ),
        None if profile == Profile::Default => None,
        None => Some(128),
    };
    Ok(Config {
        profile,
        hashes,
        compress_at,
        format,
        timestamp: p.has(&["t"]),
        force: p.has(&["f"]),
        incremental: p.has(&["i"]),
        update,
        one_fs: p.has(&["x"]),
        sign,
        key: p.value(&["k"]).map(str::to_string),
        keyfile: p.value(&["K"]).map(std::path::PathBuf::from),
    })
}
