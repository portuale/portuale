//! The candidates for the resolved version: repo ebuilds, PKGDIR and binhost binaries.

use crate::resolve::pass::*;
use portage_dep::Atom;
use portage_profile::Config;

/// The values [`candidate_pool`] reads from its caller.
pub(crate) struct CandidatePoolArgs<'a> {
    pub(crate) ctx: &'a ResolveCtx<'a>,
    pub(crate) key: &'a (String, String),
    pub(crate) config: &'a Config,
    pub(crate) current_atom: &'a str,
    pub(crate) atom: &'a Atom,
    pub(crate) bp: &'a BacktrackParams,
}

/// The candidates for the resolved version: repo ebuilds, PKGDIR and binhost binaries.
pub(crate) fn candidate_pool(args: CandidatePoolArgs<'_>) -> ControlFlow<(), Vec<Candidate>> {
    let CandidatePoolArgs {
        ctx,
        key,
        config,
        current_atom,
        atom,
        bp,
    } = args;
    // Re-derive which source the resolved version lives in; must agree
    // with what `resolve_pretend` chose.
    // Portage: depgraph.py, _wrapped_select_pkg_highest_available_imp (ebuild last resort)
    let mut repo_candidates = if ctx.usepkgonly {
        Vec::new()
    } else {
        let Ok(c) = ctx.repo_candidates(&key.0, &key.1) else {
            return ControlFlow::Break(());
        };
        c.to_vec()
    };
    // The same filters as at selection time: a binary that was not eligible
    // there cannot be the source here either.
    collect_binary_candidates(CollectBinaryCandidatesArgs {
        usepkg: ctx.usepkg,
        usepkgonly: ctx.usepkgonly,
        local_binpkg: &ctx.local_binpkg,
        atom,
        getbinpkg: ctx.getbinpkg,
        config,
        root: ctx.root,
        binpkg_respect_use: ctx.binpkg_respect_use,
        binpkg_respect_user_patches: ctx.binpkg_respect_user_patches,
        newuse: ctx.newuse,
        changed_use: ctx.changed_use,
        candidates: &mut repo_candidates,
        with_bdeps: ctx.with_bdeps,
        atom_str: current_atom,
        extra_constraints: &bp.masked_negatives_for(key),
        usepkg_exclude: ctx.usepkg_exclude,
        usepkg_include: ctx.usepkg_include,
        gate: ctx.gate(),
        changed_slot: ctx.changed_slot,
        newrepo: ctx.newrepo,
        asked_use: &asked_use_tokens(atom),
    });
    ControlFlow::Continue(repo_candidates)
}
