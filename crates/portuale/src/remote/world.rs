//! The client's world files. A remote run records on its stand-in `ROOT` with
//! the local code, and the client's binary adds the new lines on the client.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::pretend::{
    MergedPackage, WorldRecorder, add_world_atoms, read_world_atoms, read_world_sets,
    recording_line, update_world_sets_file,
};
use crate::remote::*;

/// What a remote install still owes the client's `world` and `world_sets`.
pub(crate) struct ClientWorld {
    ctx: RemoteContext,
    stand_in: PathBuf,
    recorder: Option<WorldRecorder>,
    /// The lines the client is known to have.
    known: HashSet<String>,
    /// Whether this run has put the portuale binary on the client.
    pub(crate) binary_ready: bool,
    /// The plan entries merged on the client, `pkg_postinst` included.
    pub(crate) merged: Vec<portage_repo::GraphEntry>,
    /// A merged package whose `pkg_postinst` failed.
    pub(crate) postinst_failed: bool,
    /// Whether the end of the run records its arguments, as a local run does
    /// after a success or after a failure that merged something.
    pub(crate) record: bool,
}

/// The world atoms and `@set` lines under `root`.
fn world_lines(root: &Path) -> Result<HashSet<String>, String> {
    let sets = read_world_sets(root)?;
    Ok(read_world_atoms(root)?
        .into_iter()
        .chain(sets.into_iter().map(|name| format!("@{name}")))
        .collect())
}

impl ClientWorld {
    /// Must be made before anything is recorded on `stand_in`.
    ///
    /// # Errors
    ///
    /// The stand-in's world files cannot be read.
    pub(crate) fn new(
        ctx: RemoteContext,
        stand_in: &Path,
        recorder: Option<WorldRecorder>,
    ) -> Result<Self, String> {
        Ok(Self {
            ctx,
            stand_in: stand_in.to_path_buf(),
            recorder,
            known: world_lines(stand_in)?,
            binary_ready: false,
            merged: Vec::new(),
            postinst_failed: false,
            record: false,
        })
    }

    /// Records one package right after its merge, so a run that stops later
    /// keeps it. A failure is only reported: [`Self::send`] tries again.
    pub(crate) fn unit_merged(&mut self, entry: &portage_repo::GraphEntry) {
        self.merged.push(entry.clone());
        let Some(recorder) = &self.recorder else {
            return;
        };
        let added = recorder(&MergedPackage {
            category: &entry.category,
            package: &entry.package,
            slot: entry.slot.as_deref(),
        });
        match self.send() {
            Ok(()) => added
                .iter()
                .for_each(|atom| println!("{}", recording_line(atom))),
            Err(e) => eprintln!("emerge: {e}"),
        }
    }

    /// Applies the pending package moves on the client, installing the
    /// client binary first when it is not there yet.
    ///
    /// # Errors
    ///
    /// The moves cannot reach the client vdb, a transport failure, or the
    /// client binary cannot be installed.
    pub(crate) fn ship_pending_moves(&mut self) -> Result<(), String> {
        let Some(moves) = self.ctx.moves.clone() else {
            return Ok(());
        };
        let control_dir = control_dir();
        let control = control_dir.as_deref();
        if !self.binary_ready {
            ensure_client_binary(&self.ctx, control)?;
            self.binary_ready = true;
        }
        carry_out_moves(&self.ctx, control, &moves)
    }

    /// Adds to the client the lines recorded on the stand-in since it was
    /// copied. Does nothing when there are none.
    ///
    /// # Errors
    ///
    /// A transport failure, or the client not writing its world files.
    pub(crate) fn send(&mut self) -> Result<(), String> {
        let mut lines: Vec<String> = world_lines(&self.stand_in)?
            .difference(&self.known)
            .cloned()
            .collect();
        if lines.is_empty() {
            return Ok(());
        }
        lines.sort();
        let control_dir = control_dir();
        let control = control_dir.as_deref();
        if !self.binary_ready {
            ensure_client_binary(&self.ctx, control)?;
            self.binary_ready = true;
        }
        let mut words = vec![
            client_bin_abs(&self.ctx)?,
            "__helper",
            "record-world",
            &self.ctx.root,
        ];
        words.extend(lines.iter().map(String::as_str));
        let words: Vec<String> = words.into_iter().map(sh_quote).collect();
        let output = run_script_stdin(&self.ctx, control, &(words.join(" ") + "\n"))?;
        if !output.status.success() {
            return Err(format!(
                "mrg: updating the world file on {} failed: {}",
                self.ctx.hostname,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        self.known.extend(lines);
        Ok(())
    }
}

/// `__helper record-world <root> <atom|@set>...`, run on the client. Returns
/// the exit code.
pub(crate) fn run_record_helper(argv: &[std::ffi::OsString]) -> i32 {
    let words: Vec<String> = argv
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let [root, lines @ ..] = words.as_slice() else {
        eprintln!("portuale: record-world: expected <root> <atom|@set>...");
        return 2;
    };
    let root = Path::new(root);
    let (sets, atoms): (Vec<&String>, Vec<&String>) =
        lines.iter().partition(|line| line.starts_with('@'));
    let atoms: Vec<String> = atoms.into_iter().cloned().collect();
    let sets: Vec<String> = sets.into_iter().map(|line| line[1..].to_string()).collect();
    let written = add_world_atoms(root, &atoms)
        .and_then(|()| update_world_sets_file(root, &sets, false, false));
    match written {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("portuale: record-world: {e}");
            1
        }
    }
}
