//! Characterisation table for today's `emerge` argv parser.
//!
//! Each row is a quoted argv, a tab, then `render(argv)`: the parsed options
//! (or `ERR <code>`) followed by the parser's diagnostics, quoted with `{:?}`.
//! Rows marked `# default-opts` hold an `EMERGE_DEFAULT_OPTS` value already
//! joined before the argv.
// Portage: _emerge/main.py:295, parse_opts

use super::*;

use std::process::ExitCode;

/// One golden row: the argv and the comment line that introduces it.
struct Row {
    argv: Vec<String>,
    note: Option<&'static str>,
}

impl Row {
    fn plain(argv: &[&str]) -> Row {
        Row {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            note: None,
        }
    }

    fn default_opts(argv: &[&str]) -> Row {
        Row {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            note: Some("default-opts"),
        }
    }
}

/// Reads one golden row back into argv tokens. Tokens are double-quoted with
/// `\"` and `\\` escapes, so a value may contain spaces.
fn split_argv(field: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => match chars.next() {
                Some(escaped) => current.push(escaped),
                None => current.push('\\'),
            },
            ' ' if !quoted => {
                if started {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        tokens.push(current);
    }
    tokens
}

/// Writes argv in the form [`split_argv`] reads.
fn quote_argv(argv: &[String]) -> String {
    argv.iter()
        .map(|token| {
            let escaped = token.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{escaped}\"")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Renders one argv the way the golden file records it.
fn render(argv: &[&str]) -> String {
    let owned: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    let (result, diagnostics) = capture_parse_diag(|| parse_emerge_args(&owned));
    let head = match result {
        Ok(opts) => format!("{opts:?}"),
        Err(code) => format!("ERR {}", exit_code_number(code)),
    };
    format!("{head}{diagnostics:?}")
}

/// The numeric value of a parser exit code.
fn exit_code_number(code: ExitCode) -> u8 {
    (0..=u8::MAX)
        .find(|n| code == ExitCode::from(*n))
        .expect("a parser exit code fits in u8")
}

/// Every row the golden file holds.
fn rows() -> Vec<Row> {
    let mut rows = Vec::new();

    // Flags, long and short spellings.
    for argv in [
        &["--pretend"][..],
        &["-p"],
        &["--ask-enter-invalid"],
        &["--ignore-default-opts"],
        &["--newuse"],
        &["-N"],
        &["--changed-use"],
        &["-U"],
        &["--nodeps"],
        &["-O"],
        &["--onlydeps"],
        &["-o"],
        &["--oneshot"],
        &["-1"],
        &["--tree"],
        &["-t"],
        &["--unordered-display"],
        &["--columns"],
        &["--alphabetical"],
        &["--update"],
        &["-u"],
        &["--update-if-installed"],
        &["--noreplace"],
        &["-n"],
        &["--json"],
        &["--nospinner"],
        &["--unmerge"],
        &["-C"],
        &["--depclean"],
        &["-c"],
        &["--prune"],
        &["-P"],
        &["--config"],
        &["--newrepo"],
        &["--emptytree"],
        &["-e"],
        &["--buildpkgonly"],
        &["-B"],
        &["--fetchonly"],
        &["-f"],
        &["--fetch-all-uri"],
        &["-F"],
        &["--keep-going"],
        &["--debug"],
        &["-d"],
        &["--resume"],
        &["-r"],
        &["--list-sets"],
        &["--search"],
        &["-s"],
        &["--searchdesc"],
        &["-S"],
        &["--check-news"],
        &["--regen"],
        &["--metadata"],
        &["--sync"],
        &["--clean"],
        &["--rage-clean"],
        &["--info"],
        &["--version"],
        &["--status"],
        &["--skipfirst"],
        &["--skip-first"],
        &["--root-deps"],
        &["--root-deps=True"],
        &["--root-deps=rdeps"],
    ] {
        rows.push(Row::plain(argv));
    }

    // Optional-value options, bare spelling. The `=y` and separate-word
    // spellings follow below.
    for argv in [
        &["--ask"][..],
        &["--read-news"],
        &["--onlydeps-with-rdeps"],
        &["--onlydeps-with-ideps"],
        &["--depclean-lib-check"],
        &["--deep"],
        &["--backtrack"],
        &["--dynamic-deps"],
        &["--misspell-suggestions"],
        &["--package-moves"],
        &["--implicit-system-deps"],
        &["--rebuild-if-new-slot"],
        &["--rebuild-if-unbuilt"],
        &["--rebuild-if-new-rev"],
        &["--rebuild-if-new-ver"],
        &["--binpkg-changed-deps"],
        &["--use-ebuild-visibility"],
        &["--complete-graph"],
        &["--ignore-world"],
        &["--complete-graph-if-new-use"],
        &["--complete-graph-if-new-ver"],
        &["--verbose"],
        &["--quiet"],
        &["--deselect"],
        &["--changed-deps"],
        &["--changed-deps-report"],
        &["--verbose-conflicts"],
        &["--verbose-slot-rebuilds"],
        &["--ignore-built-slot-operator-deps"],
        &["--selective"],
        &["--changed-slot"],
        &["--buildpkg"],
        &["--quiet-fail"],
        &["--quiet-build"],
        &["--fuzzy-search"],
        &["--regex-search-auto"],
        &["--jobs"],
        &["--load-average"],
        &["--with-test-deps"],
        &["--autounmask"],
        &["--autounmask-only"],
        &["--autounmask-continue"],
        &["--autounmask-keep-keywords"],
        &["--autounmask-keep-masks"],
        &["--binpkg-respect-user-patches"],
        &["--cycle-break"],
        &["--circular-deps-report"],
        &["--usepkg"],
        &["--usepkgonly"],
        &["--getbinpkg"],
        &["--getbinpkgonly"],
        &["--binpkg-respect-use"],
        &["--rebuilt-binaries"],
    ] {
        rows.push(Row::plain(argv));
    }

    // The `=y`, separate `y`, and non-value spellings, one row each.
    for (inline, separate, other) in [
        ("--ask=y", &["--ask", "y"][..], &["--ask", "foo"][..]),
        (
            "--read-news=n",
            &["--read-news", "n"],
            &["--read-news", "foo"],
        ),
        (
            "--onlydeps-with-rdeps=True",
            &["--onlydeps-with-rdeps", "n"],
            &["--onlydeps-with-rdeps", "foo"],
        ),
        (
            "--onlydeps-with-ideps=True",
            &["--onlydeps-with-ideps", "y"],
            &["--onlydeps-with-ideps", "foo"],
        ),
        (
            "--depclean-lib-check=n",
            &["--depclean-lib-check", "True"],
            &["--depclean-lib-check", "no"],
        ),
        ("--deep=2", &["--deep", "3"], &["--deep", "foo"]),
        (
            "--backtrack=5",
            &["--backtrack", "4"],
            &["--backtrack", "foo"],
        ),
        (
            "--dynamic-deps=n",
            &["--dynamic-deps", "n"],
            &["--dynamic-deps", "foo"],
        ),
        (
            "--misspell-suggestions=n",
            &["--misspell-suggestions", "n"],
            &["--misspell-suggestions", "foo"],
        ),
        (
            "--package-moves=n",
            &["--package-moves", "n"],
            &["--package-moves", "foo"],
        ),
        (
            "--implicit-system-deps=n",
            &["--implicit-system-deps", "n"],
            &["--implicit-system-deps", "foo"],
        ),
        (
            "--rebuild-if-new-slot=n",
            &["--rebuild-if-new-slot", "n"],
            &["--rebuild-if-new-slot", "foo"],
        ),
        (
            "--rebuild-if-unbuilt=True",
            &["--rebuild-if-unbuilt", "n"],
            &["--rebuild-if-unbuilt", "foo"],
        ),
        (
            "--rebuild-if-new-rev=n",
            &["--rebuild-if-new-rev", "y"],
            &["--rebuild-if-new-rev", "foo"],
        ),
        (
            "--rebuild-if-new-ver=True",
            &["--rebuild-if-new-ver", "n"],
            &["--rebuild-if-new-ver", "foo"],
        ),
        (
            "--binpkg-changed-deps=n",
            &["--binpkg-changed-deps", "n"],
            &["--binpkg-changed-deps", "foo"],
        ),
        (
            "--use-ebuild-visibility=True",
            &["--use-ebuild-visibility", "y"],
            &["--use-ebuild-visibility", "foo"],
        ),
        (
            "--complete-graph=True",
            &["--complete-graph", "n"],
            &["--complete-graph", "foo"],
        ),
        (
            "--ignore-world=n",
            &["--ignore-world", "n"],
            &["--ignore-world", "foo"],
        ),
        (
            "--complete-graph-if-new-use=n",
            &["--complete-graph-if-new-use", "n"],
            &["--complete-graph-if-new-use", "foo"],
        ),
        (
            "--complete-graph-if-new-ver=n",
            &["--complete-graph-if-new-ver", "n"],
            &["--complete-graph-if-new-ver", "foo"],
        ),
        ("--verbose=True", &["--verbose", "n"], &["--verbose", "foo"]),
        ("--quiet=n", &["--quiet", "n"], &["--quiet", "foo"]),
        (
            "--deselect=True",
            &["--deselect", "n"],
            &["--deselect", "foo"],
        ),
        (
            "--changed-deps=True",
            &["--changed-deps", "n"],
            &["--changed-deps", "foo"],
        ),
        (
            "--changed-deps-report=True",
            &["--changed-deps-report", "n"],
            &["--changed-deps-report", "foo"],
        ),
        (
            "--verbose-conflicts=True",
            &["--verbose-conflicts", "n"],
            &["--verbose-conflicts", "foo"],
        ),
        (
            "--verbose-slot-rebuilds=n",
            &["--verbose-slot-rebuilds", "y"],
            &["--verbose-slot-rebuilds", "foo"],
        ),
        (
            "--ignore-built-slot-operator-deps=n",
            &["--ignore-built-slot-operator-deps", "y"],
            &["--ignore-built-slot-operator-deps", "foo"],
        ),
        (
            "--selective=True",
            &["--selective", "n"],
            &["--selective", "foo"],
        ),
        (
            "--changed-slot=True",
            &["--changed-slot", "n"],
            &["--changed-slot", "foo"],
        ),
        ("--buildpkg=n", &["--buildpkg", "n"], &["--buildpkg", "foo"]),
        (
            "--quiet-fail=n",
            &["--quiet-fail", "n"],
            &["--quiet-fail", "foo"],
        ),
        (
            "--quiet-build=True",
            &["--quiet-build", "n"],
            &["--quiet-build", "foo"],
        ),
        (
            "--fuzzy-search=True",
            &["--fuzzy-search", "n"],
            &["--fuzzy-search", "foo"],
        ),
        (
            "--regex-search-auto=n",
            &["--regex-search-auto", "n"],
            &["--regex-search-auto", "foo"],
        ),
        ("--jobs=4", &["--jobs", "4"], &["--jobs", "foo"]),
        (
            "--load-average=2.5",
            &["--load-average", "2.5"],
            &["--load-average", "foo"],
        ),
        (
            "--with-test-deps=True",
            &["--with-test-deps", "n"],
            &["--with-test-deps", "foo"],
        ),
        (
            "--autounmask=n",
            &["--autounmask", "n"],
            &["--autounmask", "foo"],
        ),
        (
            "--autounmask-only=True",
            &["--autounmask-only", "n"],
            &["--autounmask-only", "foo"],
        ),
        (
            "--autounmask-continue=n",
            &["--autounmask-continue", "n"],
            &["--autounmask-continue", "foo"],
        ),
        (
            "--autounmask-keep-keywords=True",
            &["--autounmask-keep-keywords", "n"],
            &["--autounmask-keep-keywords", "foo"],
        ),
        (
            "--autounmask-keep-masks=True",
            &["--autounmask-keep-masks", "n"],
            &["--autounmask-keep-masks", "foo"],
        ),
        (
            "--binpkg-respect-user-patches=True",
            &["--binpkg-respect-user-patches", "n"],
            &["--binpkg-respect-user-patches", "foo"],
        ),
        (
            "--cycle-break=True",
            &["--cycle-break", "n"],
            &["--cycle-break", "foo"],
        ),
        (
            "--circular-deps-report=json",
            &["--circular-deps-report", "json"],
            &["--circular-deps-report", "foo"],
        ),
        ("--usepkg=n", &["--usepkg", "n"], &["--usepkg", "foo"]),
        (
            "--usepkgonly=n",
            &["--usepkgonly", "n"],
            &["--usepkgonly", "foo"],
        ),
        (
            "--getbinpkg=y",
            &["--getbinpkg", "y"],
            &["--getbinpkg", "foo"],
        ),
        (
            "--getbinpkgonly=n",
            &["--getbinpkgonly", "n"],
            &["--getbinpkgonly", "foo"],
        ),
        (
            "--binpkg-respect-use=n",
            &["--binpkg-respect-use", "n"],
            &["--binpkg-respect-use", "foo"],
        ),
        (
            "--rebuilt-binaries=n",
            &["--rebuilt-binaries", "n"],
            &["--rebuilt-binaries", "foo"],
        ),
    ] {
        rows.push(Row::plain(&[inline]));
        rows.push(Row::plain(separate));
        rows.push(Row::plain(other));
    }

    // Required-value options: `=value` and separate value.
    for argv in [
        &["--color", "y"][..],
        &["--color=n"],
        &["--exclude", "foo"],
        &["--exclude=foo"],
        &["--reinstall-atoms", "foo"],
        &["--reinstall-atoms=foo"],
        &["--useoldpkg-atoms", "foo"],
        &["--useoldpkg-atoms=foo"],
        &["--rebuild-exclude", "foo"],
        &["--rebuild-exclude=foo"],
        &["--rebuild-ignore", "foo"],
        &["--rebuild-ignore=foo"],
        &["--usepkg-exclude", "foo"],
        &["--usepkg-exclude=foo"],
        &["--usepkg-include", "foo"],
        &["--usepkg-include=foo"],
        &["--getbinpkg-exclude", "foo"],
        &["--getbinpkg-exclude=foo"],
        &["--getbinpkg-include", "foo"],
        &["--getbinpkg-include=foo"],
        &["--buildpkg-exclude", "foo"],
        &["--buildpkg-exclude=foo"],
        &["--shell", "bash"],
        &["--shell=brush"],
        &["--solver", "portage"],
        &["--solver=pubgrub"],
        &["--search-similarity", "50"],
        &["--search-similarity=50"],
        &["--with-bdeps", "y"],
        &["--with-bdeps=n"],
        &["--with-bdeps-auto", "y"],
        &["--with-bdeps-auto=n"],
        &["--autounmask-backtrack", "y"],
        &["--autounmask-backtrack=n"],
        &["--autounmask-use", "y"],
        &["--autounmask-use=n"],
        &["--autounmask-license", "y"],
        &["--autounmask-license=n"],
        &["--cycle-break", "y"],
        &["--cycle-break=n"],
        &["--merge-wait-scope", "none"],
        &["--merge-wait-scope=deep"],
        &["--rebuilt-binaries-timestamp", "1700000000"],
        &["--rebuilt-binaries-timestamp=1700000000"],
        &["--quickpkg-direct", "y"],
        &["--quickpkg-direct=n"],
        &["--quickpkg-direct-root", "/x"],
        &["--quickpkg-direct-root=/x"],
    ] {
        rows.push(Row::plain(argv));
    }

    // Bundles, value shorts, and the two short spellings of `--ask`/`--usepkg`.
    for argv in [
        &["-uDvN"][..],
        &["-pv"],
        &["-a"],
        &["-k"],
        &["-K"],
        &["-g"],
        &["-G"],
        &["-b"],
        &["-v"],
        &["-q"],
        &["-W"],
        &["-D"],
        &["-j"],
        &["-j4", "foo"],
        &["-j0"],
        &["-jpv"],
        &["-jabc"],
        &["-l"],
        &["-l2.5"],
        &["-l0"],
        &["-X", "foo"],
        &["-Xfoo"],
        &["-pX", "foo", "-v"],
        &["-pXfoo", "bar"],
        &["-Zp"],
        &["-pZ"],
    ] {
        rows.push(Row::plain(argv));
    }

    // Errors and hard cases.
    for argv in [
        &["--frobnicate"][..],
        &["--frobnicate=1"],
        &["--digest"],
        &["--alert", "y"],
        &["--moo"],
        &["--"],
        &["-"],
        &["-z"],
        &["--color"],
        &["--color=bogus"],
        &["--exclude"],
        &["--merge-wait-scope"],
        &["--jobs=x"],
        &["--deep=x"],
        &["--backtrack=x"],
        &["--deep", "4294967295"],
        &["--deep", "4294967296"],
        &["--deep", "12x"],
        &["--backtrack", "4294967296"],
        &["--jobs", "4294967296"],
        &["--jobs", "99999999999999999999"],
        &["--ask=bogus"],
        &["--verbose=bogus"],
        &["--usepkg=bogus"],
        &["--root-deps=bogus"],
        &["--skip-first=1"],
        &["--deep=bogus"],
        &["--load-average=0"],
        &["--search-similarity", "200"],
        &["--search-similarity", "abc"],
        &["--search-similarity", "abc", "foo"],
        &["--shell"],
        &["--shell", "zsh"],
        &["--solver"],
        &["--solver", "bogus"],
        &["--with-bdeps"],
        &["--with-bdeps", "maybe"],
        &["--with-bdeps-auto", "maybe"],
        &["--autounmask-backtrack"],
        &["--autounmask-backtrack", "maybe"],
        &["--autounmask-use"],
        &["--autounmask-use", "maybe"],
        &["--autounmask-license"],
        &["--autounmask-license", "maybe"],
        &["--autounmask-keep-keywords=maybe"],
        &["--autounmask-keep-masks=maybe"],
        &["--cycle-break=maybe"],
        &["--onlydeps-with-rdeps=maybe"],
        &["--onlydeps-with-ideps=maybe"],
        &["--merge-wait-scope", "maybe"],
        &["--rebuilt-binaries-timestamp"],
        &["--rebuilt-binaries-timestamp=x"],
        &["--quickpkg-direct"],
        &["--quickpkg-direct", "maybe"],
        &["--usepkg", "foo"],
        &["--usepkg=n", "foo"],
        &["--ask", "n", "foo"],
        &["--ask", "True", "foo"],
        &["--jobs", "4", "foo"],
    ] {
        rows.push(Row::plain(argv));
    }

    rows.push(Row::default_opts(&["--jobs=2", "--jobs=4"]));
    rows.push(Row::default_opts(&["--jobs", "2", "--jobs", "4", "foo"]));
    rows.push(Row::default_opts(&["--ask", "--ask=n"]));
    rows.push(Row::default_opts(&["--usepkg", "--usepkg=n", "foo"]));

    rows
}

/// Rewrites `args_golden.txt` from today's parser. Ignored unless
/// `PORTUALE_BLESS_ARGS_GOLDEN=1`, so a normal test run never edits the tree.
/// Portage: _emerge/main.py:295, parse_opts
#[test]
#[ignore = "run with PORTUALE_BLESS_ARGS_GOLDEN=1 to rewrite args_golden.txt"]
fn generate_golden() {
    if std::env::var("PORTUALE_BLESS_ARGS_GOLDEN").as_deref() != Ok("1") {
        eprintln!("set PORTUALE_BLESS_ARGS_GOLDEN=1 to rewrite args_golden.txt");
        return;
    }
    let mut text = String::from(
        "# One row per line: quoted argv<TAB>render(argv).\n\
         # Regenerate with PORTUALE_BLESS_ARGS_GOLDEN=1 and generate_golden.\n",
    );
    for row in rows() {
        if let Some(note) = row.note {
            text.push_str(&format!("# {note}\n"));
        }
        text.push_str(&quote_argv(&row.argv));
        text.push('\t');
        let argv: Vec<&str> = row.argv.iter().map(String::as_str).collect();
        text.push_str(&render(&argv));
        text.push('\n');
    }
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/pretend/tests/args_golden.txt");
    std::fs::write(path, text).expect("write args_golden.txt");
}

/// Every golden row still parses to the recorded options and diagnostics.
/// A row that changes is a parser change, never a re-bless.
/// Portage: _emerge/main.py:295, parse_opts
#[test]
fn golden_rows_match() {
    let golden = include_str!("args_golden.txt");
    let mut checked = 0;
    for (index, line) in golden.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((argv_field, expected)) = line.split_once('\t') else {
            panic!("args_golden.txt:{}: row has no tab", index + 1);
        };
        let owned = split_argv(argv_field);
        let argv: Vec<&str> = owned.iter().map(String::as_str).collect();
        assert_eq!(
            render(&argv),
            expected,
            "args_golden.txt:{}: {argv_field}",
            index + 1
        );
        checked += 1;
    }
    assert!(checked > 0, "args_golden.txt has no rows");
}

/// The spellings the golden table does not hold: the reporter still prints the
/// same canonical name, category word and unrecognized line as before the
/// shared table owned the recognition lists.
/// Portage: lib/_emerge/main.py:299 (the `actions` set), :325 (`argument_options`).
#[test]
fn report_option_spellings_keep_their_messages() {
    let not_implemented = |kind: &str, canonical: &str| {
        format!(
            "emerge: {kind} \"{canonical}\" is a Portage emerge {kind}, but is not yet \
             implemented in portuale -- run \"emerge --help\" for the options and actions \
             that are.\n"
        )
    };
    let unrecognized = |shown: &str| format!("emerge: error: unrecognized arguments: {shown}\n");
    let cases = [
        ("-V", not_implemented("action", "--version")),
        ("-pj", not_implemented("option", "--jobs")),
        ("-pl", not_implemented("option", "--load-average")),
        (
            "--root-deps=bogus",
            not_implemented("option", "--root-deps"),
        ),
        ("--skip-first=1", not_implemented("option", "--skip-first")),
        ("--pretend=1", unrecognized("--pretend=1")),
        ("--ask=bogus", unrecognized("--ask=bogus")),
        ("--frobnicate", unrecognized("--frobnicate")),
        ("-pZ", unrecognized("-Z")),
    ];
    for (token, expected) in cases {
        let argv = [token.to_string()];
        let (result, diagnostics) = capture_parse_diag(|| parse_emerge_args(&argv));
        assert_eq!(exit_code_number(result.unwrap_err()), 2, "{token}");
        assert_eq!(diagnostics, expected, "{token}");
    }
}

/// Every form the agent allows parses the same way in portuale.
///
/// ponte `docs/architecture.md` §2.1: the preview and the agent share one
/// parser; the accepted set is the owner's 2026-12-04 decision.
#[test]
fn allowlisted_forms_parse_alike_in_portuale() {
    for &(applet, words) in portuale_agent_proto::ALLOWLIST_EXAMPLES {
        if applet != "emerge" {
            continue;
        }
        let argv: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
        let validated = portuale_agent_proto::validate_argv(applet, &argv, &[])
            .unwrap_or_else(|error| panic!("{words:?}: {error:?}"));
        let opts =
            parse_emerge_args(&argv).unwrap_or_else(|_| panic!("portuale refuses {words:?}"));
        let atoms: Vec<&str> = opts.atom_args;
        let positionals: Vec<&str> = validated.positionals.iter().map(String::as_str).collect();
        assert_eq!(atoms, positionals, "{words:?}");
    }
}
