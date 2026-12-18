use super::*;

/// Runs `script` under `env -i bash` with the vendored `bin/` as
/// `PORTAGE_BIN_PATH` and returns its stdout.
fn run_vendored(script: &str) -> String {
    let bin_dir = bin_dir().unwrap().to_path_buf();
    let out = std::process::Command::new("bash")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("PORTAGE_BIN_PATH", &bin_dir)
        .arg("-c")
        .arg(script)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "script failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Every `*.sh` under the vendored `bin/`, plus the extensionless helpers
/// that are bash scripts.
fn vendored_shell_files() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if !path.extension().is_some_and(|e| e == "py" || e == "md")
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                out.push((path, text));
            }
        }
    }
    let mut out = Vec::new();
    walk(bin_dir().unwrap(), &mut out);
    out
}

/// Non-comment lines of a shell file.
fn code_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|l| !l.trim_start().starts_with('#'))
}

/// `__get_columns` and `ver_replacing` leave noglob as they found it, and
/// the column helpers reject a `COLUMNS` that is not a plain integer.
#[test]
fn vendored_helpers_restore_noglob_and_reject_odd_columns() {
    let out = run_vendored(
        r#"EAPI=9
source "$PORTAGE_BIN_PATH/isolated-functions.sh"
source "$PORTAGE_BIN_PATH/eapi.sh"
source "$PORTAGE_BIN_PATH/version-functions.sh"
EBUILD_PHASE=postinst REPLACING_VERSIONS="1.0 2.0"
COLUMNS=''
__get_columns </dev/null; [[ $- == *f* ]] && echo cols-leak
ver_replacing -lt 1.5 || echo rc-wrong-1
[[ $- == *f* ]] && echo ver-leak
ver_replacing -gt 5 && echo rc-wrong-2
[[ $- == *f* ]] && echo ver-leak-2
set -f
COLUMNS=''
__get_columns </dev/null; [[ $- == *f* ]] || echo cols-lost-noglob
ver_replacing -lt 1.5; [[ $- == *f* ]] || echo ver-lost-noglob
set +f
COLUMNS='1+x'; __get_columns </dev/null; echo "plus=$REPLY"
COLUMNS='7'; __get_columns </dev/null; echo "seven=$REPLY"
__is_uint '1+x' && echo uint-accepted
__is_uint 12 || echo uint-rejected
echo done
"#,
    );
    assert_eq!(out, "plus=80\nseven=7\ndone\n", "got:\n{out}");
}

/// The embedded brush has no bash 5.3 value substitutions and no
/// `local -`, and its associative keys must be plain names.
#[test]
fn vendored_bin_avoids_constructs_the_embedded_brush_lacks() {
    let mut keys_seen = 0;
    for (path, text) in vendored_shell_files() {
        for line in code_lines(&text) {
            assert!(
                !line.contains("${ ") && !line.contains("${|"),
                "{}: bash 5.3 value substitution: {line}",
                path.display()
            );
            assert!(
                !line.trim_start().starts_with("local - ")
                    && !line.trim_start().starts_with("local -\t"),
                "{}: `local -` is unsupported: {line}",
                path.display()
            );
            let mut rest = line;
            while let Some(i) = rest.find("___state[") {
                let tail = &rest[i + "___state[".len()..];
                let end = tail.find(']').expect("closing bracket");
                let key = &tail[..end];
                assert!(
                    !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                    "{}: bad ___state key {key:?}",
                    path.display()
                );
                keys_seen += 1;
                rest = &tail[end..];
            }
        }
    }
    assert!(keys_seen > 10, "the scan must have seen ___state keys");
}

/// Portage 3.0.84's `ECLASS_DEPTH` and `XARGS` are not environment
/// whitelist entries.
#[test]
fn environ_whitelist_has_neither_eclass_depth_nor_xargs() {
    assert!(!environ_whitelisted("ECLASS_DEPTH"));
    assert!(!environ_whitelisted("XARGS"));
}

/// The `PATCHES` recording in `phase-functions.sh` goes through
/// `__expand_words`: a non-empty expansion records, an empty array does
/// not. This runs the shell side the tests above only fake by hand.
#[test]
fn setup_records_src_patches_only_for_a_non_empty_patches_array() {
    let src = std::fs::read_to_string(bin_dir().unwrap().join("phase-functions.sh")).unwrap();
    assert!(
        src.contains(r#"__expand_words "${PATCHES@a}" "${PATCHES[@]}""#),
        "phase-functions.sh must record PATCHES through __expand_words"
    );
    let out = run_vendored(
        r#"source "$PORTAGE_BIN_PATH/isolated-functions.sh"
source "$PORTAGE_BIN_PATH/phase-helpers.sh"
record() { if __expand_words "${PATCHES@a}" "${PATCHES[@]}"; then echo "$1=recorded"; else echo "$1=none"; fi; }
PATCHES=( "" x ); record array
PATCHES=(); record empty
PATCHES=( "" ); record blank
unset PATCHES; record unset
PATCHES="a b"; record scalar
PATCHES=""; record scalar-empty
"#,
    );
    assert_eq!(
        out,
        "array=recorded\nempty=none\nblank=recorded\nunset=none\nscalar=recorded\nscalar-empty=none\n"
    );
}
