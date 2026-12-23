use super::*;

use portage_util::TempDir;

/// A scratch client: its root and a workdir.
struct LedgerTree {
    tmp: TempDir,
    root: std::path::PathBuf,
    work: std::path::PathBuf,
}

impl LedgerTree {
    fn fresh(tag: &str) -> Self {
        let tmp = TempDir::new(&format!("portuale-remote-ledger-{tag}"));
        let root = tmp.join("root");
        let work = tmp.join("work");
        std::fs::create_dir_all(root.join("var/db")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        Self { tmp, root, work }
    }

    fn file(&self) -> std::path::PathBuf {
        self.root.join("var/db/remote-repos")
    }
}

/// Spawn `portuale mrg --remote-list-ledger` over the local transport.
fn ledger_run(tree: &LedgerTree, extra: &[&str]) -> std::process::Output {
    let bin = s8_portuale_bin();
    assert!(bin.is_file(), "run cargo build --release -p portuale first");
    std::process::Command::new(&bin)
        .args([
            "mrg",
            "--remote-hostname",
            "localtest",
            "--remote-transport",
            "local",
            "--remote-root",
            tree.root.to_str().unwrap(),
            "--remote-workdir",
            tree.work.to_str().unwrap(),
            "--remote-list-ledger",
        ])
        .args(extra)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("portuale mrg spawns")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The ledger prints as one JSON array, oldest line first. Nothing is
/// written on the client and no client binary is installed.
#[test]
fn remote_list_ledger_prints_the_client_lines_in_order() {
    let tree = LedgerTree::fresh("order");
    let lines = "1700000001 gentoo abc123 sys-apps/beta-2.0\n\
                 1700000000 __unknown__ unknown dev-libs/alpha-1.2-r1\n";
    std::fs::write(tree.file(), lines).unwrap();
    let bindir = tree.tmp.join("bin");
    let output = ledger_run(&tree, &["--remote-portuale-dir", bindir.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "[{\"ts\":1700000001,\"repo\":\"gentoo\",\"commit\":\"abc123\",\"cpv\":\"sys-apps/beta-2.0\"},\
         {\"ts\":1700000000,\"repo\":\"__unknown__\",\"commit\":\"unknown\",\"cpv\":\"dev-libs/alpha-1.2-r1\"}]\n"
    );
    assert_eq!(text(&output.stderr), "");
    assert_eq!(std::fs::read_to_string(tree.file()).unwrap(), lines);
    assert!(!bindir.exists());
}

/// A missing or empty ledger is an empty array, and stays missing.
#[test]
fn remote_list_ledger_without_a_ledger_prints_an_empty_array() {
    let tree = LedgerTree::fresh("missing");
    for content in [None, Some("")] {
        if let Some(content) = content {
            std::fs::write(tree.file(), content).unwrap();
        }
        let output = ledger_run(&tree, &[]);
        assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
        assert_eq!(text(&output.stdout), "[]\n");
        assert_eq!(tree.file().exists(), content.is_some());
    }
}

/// A malformed line is named on stderr and left out; the others print.
#[test]
fn remote_list_ledger_warns_about_malformed_lines_and_keeps_the_rest() {
    let tree = LedgerTree::fresh("malformed");
    let mut content = b"1 gentoo a dev-libs/first-1\n\
                        soon gentoo a dev-libs/bad-ts-1\n\
                        2 gentoo a\n\
                        \n\
                        3 gentoo a dev-libs/five-1 extra\n\
                        4 gen\xfftoo a dev-libs/bytes-1\n"
        .to_vec();
    content.extend_from_slice(b"5 gentoo \"q\\ dev-libs/last-1");
    std::fs::write(tree.file(), content).unwrap();
    let output = ledger_run(&tree, &[]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let value: serde_json::Value =
        serde_json::from_str(text(&output.stdout).trim()).expect("valid JSON");
    let cpvs: Vec<&str> = value
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["cpv"].as_str().unwrap())
        .collect();
    assert_eq!(cpvs, ["dev-libs/first-1", "dev-libs/last-1"]);
    assert_eq!(value[1]["commit"], "\"q\\");
    let stderr = text(&output.stderr);
    let warned: Vec<&str> = stderr.lines().collect();
    assert_eq!(warned.len(), 4, "{stderr}");
    for (warning, number) in warned.iter().zip([2, 3, 5, 6]) {
        assert!(
            warning.starts_with(&format!("mrg: ledger line {number} is malformed, skipped:")),
            "{stderr}"
        );
    }
}

/// A ledger that exists but cannot be read is a failure, not an empty one.
#[test]
fn remote_list_ledger_unreadable_ledger_exits_one() {
    let tree = LedgerTree::fresh("unreadable");
    std::fs::create_dir_all(tree.file()).unwrap();
    let output = ledger_run(&tree, &[]);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "");
    assert!(
        text(&output.stderr).contains("reading the client ledger failed"),
        "{}",
        text(&output.stderr)
    );
}

/// The listing runs alone: everything else is a usage error.
#[test]
fn remote_list_ledger_refuses_to_be_combined() {
    let tree = LedgerTree::fresh("alone");
    for (extra, with) in [
        (&["dev-libs/a"][..], "target atoms"),
        (&["--remote-binpkg", "/x.tbz2"], "--remote-binpkg"),
        (&["--remote-list-installed"], "--remote-list-installed"),
        (&["--status"], "--status"),
        (&["--deselect"], "--deselect"),
        (&["--unmerge"], "--remote-list-ledger"),
        (&["--depclean"], "--remote-list-ledger"),
        (&["--pretend"], "--pretend"),
        (&["--pretend", "--getbinpkgonly"], "--pretend"),
        (&["--update"], "--update"),
        (&["--deep"], "--deep"),
        (&["--newuse"], "--newuse"),
        (&["--oneshot"], "--oneshot"),
    ] {
        let output = ledger_run(&tree, extra);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{extra:?}: {stderr}");
        assert_eq!(text(&output.stdout), "", "{extra:?}");
        assert!(
            stderr.contains("cannot be combined with") && stderr.contains(with),
            "{extra:?}: {stderr}"
        );
    }
}
