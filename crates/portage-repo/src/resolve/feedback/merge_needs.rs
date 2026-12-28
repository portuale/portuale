//! The last check of a plan: every package it builds finds what it needs.

use super::pin_hold::{InstalledCheck, Instance, ProviderVersions, recorded_tree};
use super::*;

/// The refusal for the first merged package whose dependency the plan does not
/// meet, or `None` for a sound plan.
///
/// A build dependency must hold when the turn of the package comes, a runtime
/// dependency at the end. An `||` group with an arm on another package counts
/// as met. What a package needs to be built or installed must be in the running
/// root, the rest in its own. There is no check for `--root-deps` on one root,
/// and none for a request that leaves dependencies out. A package with a temporary build that breaks a cycle may miss a flag until its final
/// build, so what asks for it is not checked.
pub(crate) fn unmet_merge(ctx: &ResolveCtx<'_>, result: &GraphResult) -> Option<String> {
    let partial = ctx.nodeps || ctx.onlydeps || ctx.fetchonly || ctx.buildpkgonly;
    let two_roots = ctx.cross_root().is_some();
    if partial || (ctx.root_deps_running_root.is_some() && !two_roots) {
        return None;
    }
    let entries = &result.entries;
    let target = InstalledCheck::new(ctx, entries, false);
    let running = two_roots.then(|| InstalledCheck::new(ctx, entries, true));
    let host = running.as_ref().unwrap_or(&target);
    entries.iter().enumerate().find_map(|(turn, e)| {
        let own = if e.targets_running_root {
            host
        } else {
            &target
        };
        let before: Vec<&GraphEntry> = entries[..turn]
            .iter()
            .filter(|row| row.targets_running_root == two_roots)
            .collect();
        let cpv = merge_bound_cpv(e)?;
        let input = e.dep_input.as_deref()?;
        let unmet = |check: &InstalledCheck<'_>, keys: &[&str], done: &[&GraphEntry]| {
            let text = |key: &&str| input.metadata.get(*key).cloned();
            let texts: Vec<String> = keys.iter().filter_map(text).collect();
            unmet(check, &texts, &input.use_flags, done)
        };
        let build: &[&str] = match e.source {
            CandidateSource::Ebuild => &["BDEPEND", "DEPEND"],
            CandidateSource::Binary => &[],
        };
        let found = |purpose, unmet: Option<_>| unmet.map(|(atom, i)| (purpose, atom, i));
        let (purpose, atom, instances) = found("to be built", unmet(host, build, &before))
            .or_else(|| found("to be installed", unmet(host, &["IDEPEND"], &host.entries)))
            .or_else(|| found("to run", unmet(own, &["RDEPEND", "PDEPEND"], &own.entries)))?;
        Some(refusal(&cpv, purpose, &atom, &instances))
    })
}

/// The first dependency in `texts` that no instance of its package meets once
/// `done` is merged, and those instances.
fn unmet(
    check: &InstalledCheck<'_>,
    texts: &[String],
    use_flags: &HashSet<String>,
    done: &[&GraphEntry],
) -> Option<(String, Vec<Instance>)> {
    let tree = recorded_tree(texts, use_flags, &Default::default());
    let mut names = Vec::new();
    collect_atoms(&tree, &mut names);
    names.into_iter().find_map(|(atom, provider)| {
        let temporary = check.entries.iter().any(|e| {
            (e.bootstrap.is_some() || e.cycle_use_changes.is_some())
                && (&e.category, &e.package) == (&provider.0, &provider.1)
        });
        if temporary || pprovided_matches(&atom, &check.config.package_provided) {
            return None;
        }
        let versions = ProviderVersions {
            instances: check.instances(&provider, done),
            provider: &provider,
            bindings: false,
            parent_use: use_flags,
        };
        let met = tree.iter().all(|node| versions.meet(node));
        (!met).then_some((atom, versions.instances))
    })
}

/// Every atom of a dependency tree with the package it names.
fn collect_atoms(tree: &[DepTree], out: &mut Vec<(String, (String, String))>) {
    for node in tree {
        match node {
            DepTree::AllOf(nodes) | DepTree::AnyOf(nodes) => collect_atoms(nodes, out),
            DepTree::Atom(text) => {
                // drop-ok: the walk has already reported an invalid dependency
                if let Some(atom) = parse_dep_atom(text, "merge_needs") {
                    out.push((text.clone(), (atom.category, atom.package)));
                }
            }
        }
    }
}

fn refusal(cpv: &str, purpose: &str, atom: &str, instances: &[Instance]) -> String {
    let versions: Vec<String> = instances.iter().map(Instance::describe).collect();
    let has = if versions.is_empty() {
        "nothing that provides it".to_string()
    } else {
        versions.join(" and ")
    };
    format!(
        "!!! No plan found that gives {cpv} all it needs {purpose}: it asks for\n\
         !!! {atom}, and the best plan has {has} by then.\n\
         !!! Change the USE flags or the accepted versions of these packages, or\n\
         !!! leave {cpv} out of the request."
    )
}
