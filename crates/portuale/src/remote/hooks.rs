//! The user's hook files (`/etc/portage/bashrc`, `/etc/portage/env/`, profile
//! bashrcs) for the phases that run on the client.

use crate::remote::*;
use std::path::Path;

/// Defines `hook_env`, which points a client phase at the shipped files.
pub(crate) const HOOK_ENV_SH: &str = include_str!("hook_env.sh");

/// The configuration the hook files come from.
#[derive(Clone, Copy)]
pub struct HookSource<'a> {
    pub config: &'a portage_profile::Config,
    pub config_root: &'a Path,
}

impl HookSource<'_> {
    /// Whether any package could have a hook file.
    pub(crate) fn any(&self) -> bool {
        let etc = self.config_root.join("etc/portage");
        !self.config.profile_bashrc_nodes.is_empty()
            || etc.join("bashrc").exists()
            || etc.join("env").exists()
    }

    /// The hook files one package would source in a local run.
    ///
    /// # Errors
    ///
    /// A file that exists cannot be read: its hooks must not be skipped.
    pub(crate) fn files_for(
        &self,
        category: &str,
        pf: &str,
        full_slot: &str,
    ) -> Result<HookFiles, String> {
        let (pn, version) =
            portage_repo::split_pf(pf).ok_or_else(|| format!("{pf}: not a package version"))?;
        let (pv, _) = crate::remote_bundle::split_pvr(&version);
        let etc = self.config_root.join("etc/portage");
        let profile = self
            .config
            .bashrc_files_for(&format!("{category}/{pf}:{full_slot}"));
        let paths =
            crate::ebuild_phases::phase_hook_files(crate::ebuild_phases::PhaseHookFilesArgs {
                profile_bashrc: &profile,
                portage_bashrc: Some(&etc.join("bashrc")),
                hook_dir: Some(&etc.join("env")),
                category,
                pn: &pn,
                pv: &pv,
                pf,
                slot: full_slot.split('/').next().unwrap_or(full_slot),
            });
        let mut files = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            if !path.is_file() {
                continue;
            }
            // Profile files keep their order by name.
            let name = if i < profile.len() {
                format!("profile/{i:04}")
            } else {
                let rest = path.strip_prefix(&etc).unwrap_or(path);
                format!("etc/portage/{}", rest.display())
            };
            let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            files.push((name, bytes));
        }
        Ok(HookFiles(files))
    }
}

/// Hook files by the relative path the client keeps them under.
pub(crate) struct HookFiles(Vec<(String, Vec<u8>)>);

impl HookFiles {
    /// Writes the files below `dir`.
    ///
    /// # Errors
    ///
    /// A file cannot be written.
    pub(crate) fn write(&self, dir: &Path) -> Result<(), String> {
        for (name, bytes) in &self.0 {
            let path = dir.join(name);
            let parent = path.parent().unwrap_or(dir);
            std::fs::create_dir_all(parent)
                .and_then(|()| std::fs::write(&path, bytes))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }

    /// Puts the files below `dir` on the client. Nothing to do without files.
    ///
    /// # Errors
    ///
    /// The transport or the unpacking fails.
    pub(crate) fn ship(
        &self,
        ctx: &RemoteContext,
        control: Option<&Path>,
        dir: &str,
    ) -> Result<(), String> {
        if self.0.is_empty() {
            return Ok(());
        }
        let io = |e: std::io::Error| format!("packing the hook files: {e}");
        let mut tar = tar::Builder::new(Vec::new());
        for (name, bytes) in &self.0 {
            let mut header = tar::Header::new_gnu();
            header.set_mode(0o644);
            header.set_size(bytes.len() as u64);
            tar.append_data(&mut header, name, bytes.as_slice())
                .map_err(io)?;
        }
        let quoted = sh_quote(dir);
        let run = |script: String| {
            let output = run_script_stdin(ctx, control, &script)?;
            let why = String::from_utf8_lossy(&output.stderr);
            (output.status.success().then_some(()))
                .ok_or_else(|| format!("unpacking the hook files failed: {}", why.trim()))
        };
        run(format!("mkdir -p {quoted}\n"))?;
        let packed = tar.into_inner().map_err(io)?;
        send_bytes(ctx, control, &packed, &format!("{dir}/hooks.tar"))?;
        run(format!(
            "cd {quoted} && tar -xf hooks.tar && rm -f hooks.tar\n"
        ))
    }
}

/// What [`ship_removal_hooks`] ships for which installed package.
pub(crate) struct RemovalHooksArgs<'a> {
    pub(crate) ctx: &'a RemoteContext,
    pub(crate) control: Option<&'a Path>,
    pub(crate) source: HookSource<'a>,
    pub(crate) vdb: &'a str,
    pub(crate) category: &'a str,
    pub(crate) pf: &'a str,
}

/// Puts the hook files of an installed package in a new private directory on
/// the client, which the unmerge script deletes. `None` when no hook exists.
///
/// # Errors
///
/// A hook file cannot be read, or the client cannot take it.
pub(crate) fn ship_removal_hooks(args: RemovalHooksArgs<'_>) -> Result<Option<String>, String> {
    let RemovalHooksArgs {
        ctx,
        control,
        source,
        vdb,
        category,
        pf,
    } = args;
    if !source.any() {
        return Ok(None);
    }
    let workdir = ctx.workdir.trim_end_matches('/');
    let probe = format!(
        "mkdir -p {workdir}\n\
         echo \"HOOKDIR=$(mktemp -d {template})\"\necho \"SLOT=$(cat {slot} 2>/dev/null)\"\n",
        workdir = sh_quote(workdir),
        template = sh_quote(&format!("{workdir}/.hooks.XXXXXX")),
        slot = sh_quote(&format!("{vdb}/{category}/{pf}/SLOT")),
    );
    let output = run_script_stdin(ctx, control, &probe)?;
    let values = parse_kv(&String::from_utf8_lossy(&output.stdout));
    let value = |key: &str| values.get(key).filter(|v| !v.is_empty()).cloned();
    let dir = value("HOOKDIR").ok_or("creating a directory for the hook files failed")?;
    let slot = value("SLOT").unwrap_or_else(|| "0".to_string());
    let shipped = source
        .files_for(category, pf, &slot)
        .and_then(|files| files.ship(ctx, control, &dir));
    if let Err(message) = shipped {
        let _ = run_script_stdin(ctx, control, &format!("rm -rf {}\n", sh_quote(&dir)));
        return Err(message);
    }
    Ok(Some(dir))
}

/// The configuration a client-side unmerge picks its phases with: the shipped
/// profile hooks. `None` when none were shipped.
pub(crate) fn shipped_hook_config() -> Option<portage_profile::Config> {
    std::env::var_os("MRG_HOOK_ROOT")?;
    let files = std::env::var("PORTAGE_BASHRC_FILES").unwrap_or_default();
    let node = |file: &str| portage_profile::ProfileBashrcNode {
        profile_bashrc: Some(file.into()),
        package_bashrc: Vec::new(),
    };
    Some(portage_profile::Config {
        profile_bashrc_nodes: files.lines().map(node).collect(),
        ..Default::default()
    })
}
