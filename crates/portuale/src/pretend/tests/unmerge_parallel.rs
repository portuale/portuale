use super::*;
use crate::ebuild_merge::MergeOptions;
use crate::pretend::removal::{ParallelUnmergeArgs, run_parallel_unmerge};
use portage_util::TempDir;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read as _, Write as _};

fn bz2(text: &str) -> Vec<u8> {
    let mut enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::default());
    enc.write_all(text.as_bytes()).unwrap();
    enc.finish().unwrap()
}

const HOOK_EBUILD: &str = r#"EAPI=8
SLOT="0"
S="${WORKDIR}"

src_install() { :; }

pkg_prerm() {
	local state=gone
	if [ -n "${DEPENDENT:-}" ]; then
		if [ -e "${EROOT}/usr/share/${DEPENDENT}/file" ] || [ ! -e "${EROOT}/postrm-${DEPENDENT}" ]; then
			state=present
		fi
	fi
	echo "${PN} ${state}" >> "${EROOT}/order.log"
	if [ -n "${PARTNER:-}" ]; then
		touch "${EROOT}/started-${PN}"
		local i
		for ((i=0; i<300; i++)); do
			[ -e "${EROOT}/started-${PARTNER}" ] && break
			sleep 0.05
		done
		if [ -e "${EROOT}/started-${PARTNER}" ]; then
			state=concurrent
		else
			state=alone
		fi
		echo "${PN} ${state}" >> "${EROOT}/order.log"
	fi
}

pkg_postrm() {
	touch "${EROOT}/postrm-${P}"
}
"#;

fn template_environment(tmp: &Path) -> String {
    let root = tmp.join("template-root");
    let ptmp = tmp.join("template-tmp");
    let pkg_dir = tmp.join("template-repo/dev-libs/orderpkg");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&ptmp).unwrap();
    std::fs::create_dir_all(&pkg_dir).unwrap();
    let ebuild = pkg_dir.join("orderpkg-1.0.ebuild");
    std::fs::write(&ebuild, HOOK_EBUILD).unwrap();
    let status =
        crate::ebuild_merge::run_merge(&ebuild, &root, &ptmp, &MergeOptions::default(), None)
            .expect("template merge succeeds");
    assert_eq!(status, 0);
    let bytes =
        std::fs::read(root.join("var/db/pkg/dev-libs/orderpkg-1.0/environment.bz2")).unwrap();
    let mut decoder = bzip2::read::BzDecoder::new(&bytes[..]);
    let mut text = String::new();
    decoder.read_to_string(&mut text).unwrap();
    text
}

struct Seed<'a> {
    root: &'a Path,
    template: &'a str,
}

impl Seed<'_> {
    fn package(&self, pn: &str, version: &str, exports: &str, contents: &str) {
        let pf = format!("{pn}-{version}");
        let entry = self.root.join("var/db/pkg/dev-libs").join(&pf);
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::write(entry.join("SLOT"), "0\n").unwrap();
        std::fs::write(entry.join("COUNTER"), "1\n").unwrap();
        std::fs::write(entry.join("DEFINED_PHASES"), " install postrm prerm\n").unwrap();
        std::fs::write(entry.join("CONTENTS"), contents).unwrap();
        std::fs::write(entry.join(format!("{pf}.ebuild")), "EAPI=8\nSLOT=\"0\"\n").unwrap();
        let env = format!("{}\n{exports}\n", self.template);
        std::fs::write(entry.join("environment.bz2"), bz2(&env)).unwrap();
    }
}

fn write_order_pkg(seed: &Seed<'_>, root: &Path, pn: &str, exports: &str) {
    let dir = root.join("usr/share").join(format!("{pn}-1"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("file"), b"payload").unwrap();
    let contents = format!(
        "dir /usr/share\n\
         dir /usr/share/{pn}-1\n\
         obj /usr/share/{pn}-1/file deadbeef 1\n"
    );
    seed.package(pn, "1", exports, &contents);
}

struct ParallelCase<'a> {
    root: &'a Path,
    ptmp: &'a Path,
    options: &'a MergeOptions,
    removal_list: &'a [(String, String, String)],
    deps: &'a BTreeMap<String, BTreeSet<String>>,
    jobs: usize,
}

fn run_parallel(case: ParallelCase<'_>) -> Result<(), ExitCode> {
    let ParallelCase {
        root,
        ptmp,
        options,
        removal_list,
        deps,
        jobs,
    } = case;
    let color = Colorizer::new(false);
    run_parallel_unmerge(ParallelUnmergeArgs {
        root,
        portage_tmpdir: ptmp,
        scratch: &ptmp.join("scratch"),
        removal_list,
        deps,
        options,
        backup: None,
        resolved_features: "",
        color: &color,
        jobs,
        load_average: None,
        clean_world: true,
    })
}

#[test]
fn parallel_unmerge_respects_dependent_order_and_runs_partners_concurrently() {
    let tmp = TempDir::new("pretend-parallel-unmerge");
    let root = tmp.join("root");
    let ptmp = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&ptmp).unwrap();
    let template = template_environment(&tmp);
    let seed = Seed {
        root: &root,
        template: &template,
    };
    write_order_pkg(&seed, &root, "A", "");
    write_order_pkg(&seed, &root, "B", "export DEPENDENT=A-1");
    write_order_pkg(&seed, &root, "C", "export DEPENDENT=B-1");
    write_order_pkg(&seed, &root, "D", "export PARTNER=E");
    write_order_pkg(&seed, &root, "E", "export PARTNER=D");

    let removal_list: Vec<(String, String, String)> = ["A", "B", "C", "D", "E"]
        .into_iter()
        .map(|pn| ("dev-libs".to_string(), pn.to_string(), "1".to_string()))
        .collect();
    let cpv = |pn: &str| format!("dev-libs/{pn}-1");
    let deps = BTreeMap::from([
        (cpv("B"), BTreeSet::from([cpv("A")])),
        (cpv("C"), BTreeSet::from([cpv("B")])),
    ]);
    let options = MergeOptions::default();
    run_parallel(ParallelCase {
        root: &root,
        ptmp: &ptmp,
        options: &options,
        removal_list: &removal_list,
        deps: &deps,
        jobs: 4,
    })
    .expect("parallel unmerge succeeds");

    for pn in ["A", "B", "C", "D", "E"] {
        assert!(
            !root
                .join("var/db/pkg/dev-libs")
                .join(format!("{pn}-1"))
                .exists(),
            "{pn} must be unmerged"
        );
        assert!(
            !root.join("usr/share").join(format!("{pn}-1")).exists(),
            "{pn} payload directory must be gone"
        );
    }
    let order: BTreeSet<String> = std::fs::read_to_string(root.join("order.log"))
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(
        order,
        BTreeSet::from([
            "A gone".to_string(),
            "B gone".to_string(),
            "C gone".to_string(),
            "D gone".to_string(),
            "E gone".to_string(),
            "D concurrent".to_string(),
            "E concurrent".to_string(),
        ])
    );
}

#[test]
fn parallel_unmerge_failure_stops_new_work_and_keeps_the_waiters() {
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = TempDir::new("pretend-parallel-unmerge-fail");
    let root = tmp.join("root");
    let ptmp = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&ptmp).unwrap();
    let template = template_environment(&tmp);
    let seed = Seed {
        root: &root,
        template: &template,
    };
    write_order_pkg(&seed, &root, "A", "");
    write_order_pkg(&seed, &root, "B", "export DEPENDENT=A-1");
    write_order_pkg(&seed, &root, "C", "export DEPENDENT=B-1");
    let b_dir = root.join("usr/share/B-1");
    std::fs::set_permissions(&b_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

    let removal_list: Vec<(String, String, String)> = ["A", "B", "C"]
        .into_iter()
        .map(|pn| ("dev-libs".to_string(), pn.to_string(), "1".to_string()))
        .collect();
    let cpv = |pn: &str| format!("dev-libs/{pn}-1");
    let deps = BTreeMap::from([
        (cpv("B"), BTreeSet::from([cpv("A")])),
        (cpv("C"), BTreeSet::from([cpv("B")])),
    ]);
    let options = MergeOptions::default();
    let result = run_parallel(ParallelCase {
        root: &root,
        ptmp: &ptmp,
        options: &options,
        removal_list: &removal_list,
        deps: &deps,
        jobs: 4,
    });
    assert_eq!(
        format!("{:?}", result.expect_err("the unmerge of B must fail")),
        format!("{:?}", ExitCode::from(1)),
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/A-1").exists(),
        "A must be unmerged"
    );
    assert!(
        root.join("var/db/pkg/dev-libs/B-1").is_dir(),
        "B must stay installed after its failure"
    );
    assert!(
        root.join("var/db/pkg/dev-libs/C-1").is_dir(),
        "C must never start after B failed"
    );
    let log = ptmp.join("portage/dev-libs/B-1/temp/build.log");
    assert!(log.is_file(), "the failed package's log must exist");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("B-1/file"), "log: {text}");
    std::fs::set_permissions(&b_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn parallel_unmerge_makes_a_directory_symlink_owner_wait_for_the_files_beneath_it() {
    let tmp = TempDir::new("pretend-parallel-unmerge-symlink");
    let root = tmp.join("root");
    let ptmp = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&ptmp).unwrap();
    let template = template_environment(&tmp);
    let seed = Seed {
        root: &root,
        template: &template,
    };
    // L owns the symlink /usr/share/link -> real; M owns a file through it.
    std::fs::create_dir_all(root.join("usr/share/real")).unwrap();
    std::fs::write(root.join("usr/share/real/file"), b"payload").unwrap();
    std::os::unix::fs::symlink("real", root.join("usr/share/link")).unwrap();
    let link_mtime = crate::ebuild_merge::mtime_secs(
        &std::fs::symlink_metadata(root.join("usr/share/link")).unwrap(),
    )
    .unwrap();
    let contents_l = format!("dir /usr/share\nsym /usr/share/link -> real {link_mtime}\n");
    seed.package("L", "1", "", &contents_l);
    let contents_m = "dir /usr/share\nobj /usr/share/link/file deadbeef 1\n";
    seed.package("M", "1", "", contents_m);

    let removal_list = vec![
        ("dev-libs".to_string(), "L".to_string(), "1".to_string()),
        ("dev-libs".to_string(), "M".to_string(), "1".to_string()),
    ];
    let deps = BTreeMap::new();
    let options = MergeOptions::default();
    run_parallel(ParallelCase {
        root: &root,
        ptmp: &ptmp,
        options: &options,
        removal_list: &removal_list,
        deps: &deps,
        jobs: 4,
    })
    .expect("unmerge succeeds");
    assert!(
        !root.join("usr/share/link").symlink_metadata().is_ok(),
        "the symlink to the directory must not be left behind"
    );
    assert!(!root.join("usr/share/real/file").exists());
    assert!(!root.join("var/db/pkg/dev-libs/L-1").exists());
    assert!(!root.join("var/db/pkg/dev-libs/M-1").exists());
}

#[test]
fn concurrent_world_deselects_lose_no_removal() {
    let tmp = TempDir::new("pretend-parallel-world-deselect");
    let root = tmp.join("root");
    let names: Vec<String> = (0..16).map(|i| format!("pkg{i}")).collect();
    let world: String = names.iter().map(|n| format!("dev-libs/{n}\n")).collect();
    std::fs::create_dir_all(root.join("var/lib/portage")).unwrap();
    std::fs::write(root.join("var/lib/portage/world"), world).unwrap();
    let barrier = std::sync::Barrier::new(names.len());
    std::thread::scope(|scope| {
        for name in &names {
            let (root, barrier) = (&root, &barrier);
            scope.spawn(move || {
                barrier.wait();
                deselect_from_world(root, "dev-libs", name).unwrap();
            });
        }
    });
    let left = read_world_atoms(&root).unwrap();
    assert!(left.is_empty(), "removals lost: {left:?}");
}

#[test]
fn a_failing_parallel_unmerge_reports_not_unmerged_and_the_task_code() {
    let deps = BTreeMap::from([("C".to_string(), BTreeSet::from(["B".to_string()]))]);
    let cpvs: Vec<String> = ["B", "C"].into_iter().map(String::from).collect();
    let mut scheduler = UnmergeScheduler::new(&cpvs, &deps);
    let worker = |_: &str| UnmergeTaskResult {
        status: Err("boom".to_string()),
        returncode: 3,
        log_path: None,
    };
    run_unmerge_scheduler(&mut scheduler, 2, None, &|_| {}, &worker);
    let (report, code) = parallel_failure_report(&scheduler);
    assert_eq!(code, 3);
    assert!(report.contains("!!! unmerge FAILURE: B\n"), "{report}");
    assert!(report.contains("!!! Not unmerged: C\n"), "{report}");
}
