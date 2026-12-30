//! Installed packages a plan keeps but must build again.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use portage_dep::SlotOperator;
use portage_profile::Config;
use portage_repo::EffectiveUseFlagsArgs;
use portage_use_reduce::{
    AltPreference, MatchMode, UseReduceFlatDisjunctiveArgs, use_reduce_flat_disjunctive,
};
use portage_vdb::EntryKey;

use crate::{DEP_KEYS, Memos, World};

/// The `*DEPEND` variables whose `:=` binding breaks an installed package
/// the walk from the world did not reach.
const OUTSIDE_WALK_KEYS: [&str; 3] = ["RDEPEND", "PDEPEND", "IDEPEND"];

impl World {
    /// One installed package the plan does not replace: its `cat/pkg:slot`
    /// node at the main slot, with the installed record. The set `plan_json`
    /// prints as `kept`, so the two cannot drift.
    pub fn kept_installed(
        &self,
        root: &std::path::Path,
    ) -> Vec<(String, portage_repo::InstalledPackage)> {
        self.kept_of(&portage_repo::all_installed_packages(root))
    }

    /// [`World::kept_installed`] over an already-read installed list.
    fn kept_of(
        &self,
        installed: &[portage_repo::InstalledPackage],
    ) -> Vec<(String, portage_repo::InstalledPackage)> {
        // `World::change`, not the slot's own: a kept package the plan builds
        // again is replaced too, even though its version does not move.
        let changed: HashSet<String> = self
            .slots
            .iter()
            .filter(|s| self.change(s).is_some())
            .map(|s| s.node())
            .collect();
        installed
            .iter()
            .filter(|p| {
                let slot = p.slot.split('/').next().unwrap_or_default();
                !changed.contains(&format!("{}/{}:{slot}", p.category, p.package))
            })
            .map(|p| {
                let slot = p.slot.split('/').next().unwrap_or_default();
                (format!("{}/{}:{slot}", p.category, p.package), p.clone())
            })
            .collect()
    }
}

/// The end of a plan as a depclean reads it.
pub(crate) struct PlanEnd {
    /// The sets and what the merged packages the sets reach need.
    pub(crate) seeds: Vec<String>,
    /// Installed `cat/pkg-ver`s the plan replaces with another version.
    pub(crate) replaced: HashSet<String>,
    /// Installed `cat/pkg-ver`s the walk from the sets keeps.
    pub(crate) needed: HashSet<String>,
}

impl World {
    /// The [`PlanEnd`] of this plan.
    pub(crate) fn end(&self) -> PlanEnd {
        let merged: Vec<&crate::SlotSet> = self
            .slots
            .iter()
            .filter(|s| self.change(s).is_some())
            .collect();
        let merged_cps: HashSet<&str> = merged.iter().map(|s| s.cp.as_str()).collect();
        let mut seeds = self.sets.clone();
        seeds.extend(
            merged
                .iter()
                .filter(|s| self.walked.contains(&s.node()))
                .filter_map(|s| self.node_atoms.get(&s.node()))
                .flat_map(|atoms| atoms.keys())
                .filter(|a| {
                    portage_dep::parse_atom(a).is_some_and(|a| {
                        !merged_cps.contains(format!("{}/{}", a.category, a.package).as_str())
                    })
                })
                .cloned(),
        );
        let replaced = merged
            .iter()
            .filter_map(|s| {
                let have = s.installed.as_ref()?;
                (s.chosen()?.version != *have).then(|| format!("{}-{have}", s.cp))
            })
            .collect();
        let needed = self
            .slots
            .iter()
            .filter(|s| self.walked.contains(&s.node()) && self.change(s).is_none())
            .filter_map(|s| Some(format!("{}-{}", s.cp, s.installed.as_ref()?)))
            .collect();
        PlanEnd {
            seeds,
            replaced,
            needed,
        }
    }
}

/// A stale slot-operator binding the plan does not repair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedBinding {
    /// `cat/pkg` of the kept consumer.
    pub consumer: String,
    /// The recorded atom that forbids the repair, or the stale `:=` atom
    /// itself when the consumer has no visible ebuild in its installed slot.
    pub atom: String,
    /// `cat/pkg-ver` of the provider version the plan leaves behind; `None`
    /// when the consumer has no visible ebuild in its installed slot.
    pub provider: Option<String>,
}

/// An installed consumer outside the walk that keeps the plan from moving a
/// provider: it stays as it is, and its recorded pin counts as a requester.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    /// `cat/pkg-ver` of the installed consumer.
    pub consumer: String,
    /// The recorded atoms that the plan's choice would break.
    pub atoms: Vec<String>,
    /// `(category, package)` of the providers they name.
    pub providers: Vec<(String, String)>,
}

/// One refusal, with the hold that would keep the provider where it is
/// when the consumer has no route to follow the upgrade.
pub(crate) struct Refusal {
    binding: RefusedBinding,
    hold: Option<Box<Hold>>,
    /// The consumer records no stale `:=` atom, only a version pin.
    pin_only: bool,
}

impl From<RefusedBinding> for Refusal {
    fn from(binding: RefusedBinding) -> Self {
        Refusal {
            binding,
            hold: None,
            pin_only: false,
        }
    }
}

/// What [`slot_operator`] reports: the kept consumers a rebuild repairs,
/// the stale bindings it does not, and the holds it could take instead.
pub(crate) struct StaleBindings {
    pub(crate) rebuild: BTreeSet<String>,
    pub(crate) refused: Vec<RefusedBinding>,
    pub(crate) holdable: Vec<Hold>,
    /// The consumers of `refused` that a depclean removes.
    pub(crate) abandoned: BTreeSet<String>,
    /// The rows of `refused` for such a consumer that records only a version pin.
    pub(crate) abandoned_pins: Vec<RefusedBinding>,
}

/// The recorded `USE` of the installed `key`, `+`/`-` markers stripped.
fn recorded_use(db: &Arc<dyn portage_vdb::InstalledDb>, key: &EntryKey) -> HashSet<String> {
    db.aux_get(key, "USE")
        .ok()
        .flatten()
        .unwrap_or_default()
        .split_whitespace()
        .map(|f| f.trim_start_matches(['+', '-']).to_string())
        .collect()
}

/// The non-blocker atoms of one recorded `*DEPEND` text, with `||` groups
/// and `flag? ( )` conditionals reduced against the installed `USE` the way
/// the planner reduces tree metadata. `None` when the text does not reduce:
/// the caller falls back to the tree ebuild.
fn reduced_recorded_atoms(
    text: &str,
    use_flags: &HashSet<String>,
    memos: &Memos,
    config: &Config,
) -> Option<Vec<String>> {
    reduced_atoms_by(text, use_flags, &mut |branch| {
        memos.branch_preference(branch, config)
    })
}

/// [`reduced_recorded_atoms`] with the caller's ranking of `||` branches.
fn reduced_atoms_by(
    text: &str,
    use_flags: &HashSet<String>,
    preference: &mut impl FnMut(&[String]) -> AltPreference,
) -> Option<Vec<String>> {
    let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
    let mut first = |_: &[Vec<String>]| 0usize;
    let flat = use_reduce_flat_disjunctive(
        UseReduceFlatDisjunctiveArgs {
            tokens: &tokens,
            uselist: use_flags,
            mode: MatchMode::Normal,
            empty_groups_always_true: true,
            tie_break: &mut first,
        },
        preference,
    )
    .ok()?;
    Some(
        flat.into_iter()
            .map(|tok| portage_dep::evaluate_atom_conditionals(&tok, use_flags).unwrap_or(tok))
            .collect(),
    )
}

/// Whether the chosen ebuild's tree metadata still names any of the stale
/// providers, evaluated against its effective USE: a rebuild re-records the
/// live dependencies, so a tree that dropped them has nothing stale left to
/// repair. Unreadable metadata counts as naming (the pin stands).
fn tree_names_provider(args: TreeNamesProviderArgs<'_>) -> bool {
    let TreeNamesProviderArgs {
        chosen,
        category,
        package,
        providers,
        keys,
        memos,
        config,
    } = args;
    let pf = format!("{package}-{}", chosen.version);
    let Ok(meta) = portage_repo::repo_aux_metadata(&chosen.repo_location, category, &pf) else {
        return true;
    };
    let use_flags: HashSet<String> = portage_repo::effective_use_flags(EffectiveUseFlagsArgs {
        config,
        iuse: &chosen.iuse,
        keywords: &chosen.keywords,
        candidate_str: &chosen.match_str(category, package),
        build_id: None,
        category,
        package,
        eapi: &chosen.eapi,
        masked_use: &chosen.masked_use,
        restrict: &chosen.restrict,
        properties: &chosen.properties,
    })
    .iter()
    .cloned()
    .collect();
    keys.iter().any(|dep| {
        let text = meta.get(*dep).map(String::as_str).unwrap_or_default();
        reduced_recorded_atoms(text, &use_flags, memos, config)
            .unwrap_or_default()
            .iter()
            .filter_map(|tok| portage_repo::parse_dep_atom(tok, "rebuild_naming"))
            .any(|a| {
                a.blocker == portage_dep::Blocker::None
                    && providers.contains(&(a.category, a.package))
            })
    })
}

/// The chosen ebuild's tree atoms over `keys`, with `||` groups and USE
/// conditionals reduced the way the planner reduces them. `None` when the
/// metadata is unreadable or a text does not reduce.
fn tree_reduced_atoms(args: TreeNamesProviderArgs<'_>, keys: &[&str]) -> Option<Vec<String>> {
    let pf = format!("{}-{}", args.package, args.chosen.version);
    let meta =
        portage_repo::repo_aux_metadata(&args.chosen.repo_location, args.category, &pf).ok()?;
    let use_flags: HashSet<String> = portage_repo::effective_use_flags(EffectiveUseFlagsArgs {
        config: args.config,
        iuse: &args.chosen.iuse,
        keywords: &args.chosen.keywords,
        candidate_str: &args.chosen.match_str(args.category, args.package),
        build_id: None,
        category: args.category,
        package: args.package,
        eapi: &args.chosen.eapi,
        masked_use: &args.chosen.masked_use,
        restrict: &args.chosen.restrict,
        properties: &args.chosen.properties,
    })
    .iter()
    .cloned()
    .collect();
    let mut out = Vec::new();
    for key in keys {
        let text = meta.get(*key).map(String::as_str).unwrap_or_default();
        out.extend(reduced_recorded_atoms(
            text,
            &use_flags,
            args.memos,
            args.config,
        )?);
    }
    Some(out)
}

/// Arguments of [`tree_names_provider`].
#[derive(Clone, Copy)]
struct TreeNamesProviderArgs<'a> {
    chosen: &'a portage_repo::Candidate,
    category: &'a str,
    package: &'a str,
    providers: &'a [(String, String)],
    keys: &'a [&'a str],
    memos: &'a Memos<'a>,
    config: &'a Config,
}

/// One stale-binding scan: the plan, the installed records read once, and
/// what the reduction of recorded text needs.
struct Scan<'a> {
    world: &'a World,
    db: Arc<dyn portage_vdb::InstalledDb>,
    /// `(category, package, slot)` -> the installed version, first found.
    installed: HashMap<(String, String, String), String>,
    memos: &'a Memos<'a>,
    config: &'a Config,
    config_root: &'a std::path::Path,
    root: &'a std::path::Path,
    /// What a depclean keeps at the end of the plan, read when first asked.
    kept: OnceCell<HashSet<String>>,
    /// `cat/pkg` of each installed version the plan replaces.
    replaced: HashSet<String>,
}

/// The refusal of `atom` for the kept `installed` consumer.
fn refuse(
    installed: &portage_repo::InstalledPackage,
    atom: &str,
    provider: Option<String>,
) -> RefusedBinding {
    RefusedBinding {
        consumer: format!("{}/{}", installed.category, installed.package),
        atom: atom.to_string(),
        provider,
    }
}

/// One recorded atom the plan's choice breaks: the refusal, the provider it
/// names and the version the plan chooses there (`cat/pkg-ver:slot/sub`).
struct HoldBack {
    refusal: RefusedBinding,
    provider: (String, String),
    new: String,
}

impl Scan<'_> {
    /// Whether a depclean removes `installed`, at `node`, once the plan is
    /// done (charter property 1). Without any set nobody can tell.
    fn abandoned(&self, node: &str, installed: &portage_repo::InstalledPackage) -> bool {
        if self.world.sets.is_empty() || self.world.walked.contains(node) {
            return false;
        }
        let kept = self.kept.get_or_init(|| {
            let end = self.world.end();
            portage_repo::kept_at_end_of(portage_repo::PlanEndFacts {
                root: self.root,
                config: self.config,
                repos: self.memos.repos,
                // No `--dynamic-deps` flag reaches this crate: the default.
                dynamic_deps: true,
                ignore_built_slot_operator_deps: false,
                seeds: &end.seeds,
                replaced: &end.replaced,
                needed: &end.needed,
            })
        });
        !kept.contains(&installed.cpv())
    }

    /// The sub-slot and `cat/pkg-ver` of the provider version the plan leaves
    /// behind in `(category, package, slot)`: the chosen version when the
    /// plan changes the slot, else the installed one. `None` when neither
    /// exists.
    fn final_provider(
        &self,
        (category, package, slot): (&str, &str, &str),
    ) -> Option<(String, String)> {
        let cp = format!("{category}/{package}");
        if let Some(s) = self
            .world
            .slots
            .iter()
            .find(|s| s.cp == cp && s.slot == slot)
            && s.change().is_some()
        {
            let chosen = s.chosen()?;
            return Some((chosen.sub_slot.clone(), format!("{cp}-{}", chosen.version)));
        }
        self.installed_provider((category, package, slot))
    }

    /// The sub-slot and `cat/pkg-ver` installed in `(category, package,
    /// slot)`.
    fn installed_provider(
        &self,
        (category, package, slot): (&str, &str, &str),
    ) -> Option<(String, String)> {
        let cp = format!("{category}/{package}");
        let key = (category.to_string(), package.to_string(), slot.to_string());
        let version = self.installed.get(&key)?;
        let raw = self
            .db
            .aux_get(
                &EntryKey::new(category, format!("{package}-{version}")),
                "SLOT",
            )
            .ok()
            .flatten()
            .unwrap_or_default();
        // PMS: a `SLOT` without a sub-slot part carries an implicit sub-slot
        // equal to the slot; an empty read means the entry is gone.
        let sub = raw.split_once('/').map_or(raw.as_str(), |(_, sub)| sub);
        (!sub.is_empty()).then(|| (sub.to_string(), format!("{cp}-{version}")))
    }

    /// Whether an installed or newly merged version matches `atom` once the
    /// plan is done. A blocker needs no match.
    fn met_at_end(&self, atom: &str, use_flags: &HashSet<String>) -> bool {
        let evaluated = portage_dep::evaluate_atom_conditionals(atom, use_flags);
        let atom = evaluated.as_deref().unwrap_or(atom);
        let Some(a) = portage_repo::parse_dep_atom(atom, "rebuild_met") else {
            return false;
        };
        if a.blocker != portage_dep::Blocker::None {
            return true;
        }
        let cp = format!("{}/{}", a.category, a.package);
        let changed = || {
            self.world
                .slots
                .iter()
                .filter(|s| s.cp == cp && s.change().is_some())
        };
        if changed().any(|s| {
            s.chosen().is_some_and(|next| {
                self.memos
                    .atom_matches(atom, next, (&a.category, &a.package), self.config)
            })
        }) {
            return true;
        }
        // USE dependencies are not checked against an installed version.
        let bare = portage_dep::without_use(atom);
        let bare = bare.split("::").next().unwrap_or(bare);
        self.installed
            .keys()
            .filter(|(category, package, slot)| {
                *category == a.category
                    && *package == a.package
                    && !changed().any(|s| s.slot == *slot)
            })
            .any(|(category, package, slot)| {
                self.final_provider((category, package, slot))
                    .is_some_and(|(sub, cpv)| {
                        let have = format!("{cpv}:{slot}/{sub}");
                        portage_dep::match_from_list(bare, &[have.as_str()])
                            .is_some_and(|m| !m.is_empty())
                    })
            })
    }

    /// How a recorded `||` branch ranks when looking for lost pins: a branch
    /// still met at the end of the plan wins over every other.
    fn end_preference(&self, branch: &[String], use_flags: &HashSet<String>) -> AltPreference {
        if branch.iter().all(|a| self.met_at_end(a, use_flags)) {
            AltPreference::BestVisibleInstalled
        } else {
            self.memos
                .branch_preference(branch, self.config)
                .min(AltPreference::BestVisibleAvailable)
        }
    }

    /// The recorded `:=` atoms in `texts` naming a sub-slot the final
    /// provider version no longer has.
    fn stale_atoms(&self, texts: &[String]) -> Vec<String> {
        let mut raw: Vec<String> = Vec::new();
        for tok in texts.iter().flat_map(|t| t.split_whitespace()) {
            let Some(a) = portage_repo::parse_dep_atom(tok, "rebuild_stale") else {
                continue;
            };
            let (Some(slot), Some(recorded)) = (&a.slot, &a.sub_slot) else {
                continue;
            };
            if a.blocker != portage_dep::Blocker::None
                || a.slot_operator != Some(SlotOperator::Equals)
                || recorded == "*"
            {
                continue;
            }
            let Some((sub, _)) = self.final_provider((&a.category, &a.package, slot)) else {
                continue;
            };
            if sub != *recorded && !raw.iter().any(|t| t == tok) {
                raw.push(tok.to_string());
            }
        }
        raw
    }

    /// Every recorded non-`:=` atom of `reduced` that the version the plan
    /// chooses in a slot it changes no longer matches.
    fn held_back(
        &self,
        installed: &portage_repo::InstalledPackage,
        reduced: &[String],
    ) -> Vec<HoldBack> {
        let mut hits = Vec::new();
        for tok in reduced {
            let Some(a) = portage_repo::parse_dep_atom(tok, "rebuild_holdback") else {
                continue;
            };
            if a.blocker != portage_dep::Blocker::None
                || a.slot_operator == Some(SlotOperator::Equals)
            {
                continue;
            }
            let cp = format!("{}/{}", a.category, a.package);
            for s in self
                .world
                .slots
                .iter()
                .filter(|s| s.cp == cp && s.change().is_some())
            {
                if a.slot.as_ref().is_some_and(|want| *want != s.slot) {
                    continue;
                }
                let Some(next) = s.chosen() else {
                    continue;
                };
                if !self
                    .memos
                    .atom_matches(tok, next, (&a.category, &a.package), self.config)
                {
                    hits.push(self.hold_back(installed, tok, &a, (s, next)));
                    break;
                }
            }
        }
        hits
    }

    /// The [`HoldBack`] of the recorded `tok`, parsed as `a`, against the
    /// version `next` the plan chooses in slot `s`.
    fn hold_back(
        &self,
        installed: &portage_repo::InstalledPackage,
        tok: &str,
        a: &portage_dep::Atom,
        (s, next): (&crate::SlotSet, &portage_repo::Candidate),
    ) -> HoldBack {
        let provider = self
            .final_provider((&a.category, &a.package, &s.slot))
            .map(|(_, cpv)| cpv);
        HoldBack {
            refusal: refuse(installed, tok, provider),
            provider: (a.category.clone(), a.package.clone()),
            // match-str-ok: partial form (no ::repo) built from the chosen candidate's fields
            new: format!("{}-{}:{}/{}", s.cp, next.version, s.slot, next.sub_slot),
        }
    }

    /// The stale `:=` atoms the installed provider still meets: the plan
    /// would break them by changing its slot. An atom already broken is left
    /// out.
    fn still_met(
        &self,
        installed: &portage_repo::InstalledPackage,
        stale: &[&String],
    ) -> Vec<HoldBack> {
        stale
            .iter()
            .filter_map(|tok| {
                let a = portage_repo::parse_dep_atom(tok, "rebuild_stale")?;
                let slot = a.slot.as_deref()?;
                let (sub, _) = self.installed_provider((&a.category, &a.package, slot))?;
                if a.sub_slot.as_deref() != Some(sub.as_str()) {
                    return None;
                }
                let cp = format!("{}/{}", a.category, a.package);
                let s = self
                    .world
                    .slots
                    .iter()
                    .find(|s| s.cp == cp && s.slot == slot && s.change().is_some())?;
                Some(self.hold_back(installed, tok, &a, (s, s.chosen()?)))
            })
            .collect()
    }

    /// Whether any token of `texts` names a package whose installed version
    /// the plan replaces: a cheap filter before the texts are reduced.
    fn names_replaced(&self, texts: &[String]) -> bool {
        texts
            .iter()
            .flat_map(|t| t.split_whitespace())
            .filter_map(|tok| portage_repo::parse_dep_atom(tok, "rebuild_replaced"))
            .any(|a| {
                self.replaced
                    .contains(&format!("{}/{}", a.category, a.package))
            })
    }

    /// The recorded pins the plan breaks: the atom matches the installed
    /// version of a slot the plan changes and no version of the package left
    /// at the end of the plan.
    fn lost_pins(
        &self,
        installed: &portage_repo::InstalledPackage,
        reduced: &[String],
    ) -> Vec<HoldBack> {
        let mut hits = self.held_back(installed, reduced);
        hits.retain(|hit| {
            let atom = hit.refusal.atom.as_str();
            let bare = portage_dep::without_use(atom);
            let bare = bare.split("::").next().unwrap_or(bare);
            let cp = format!("{}/{}", hit.provider.0, hit.provider.1);
            let matches_old = |s: &crate::SlotSet| {
                s.installed.as_deref().is_some_and(|have| {
                    let old = format!("{cp}-{have}:{}", s.slot);
                    portage_dep::match_from_list(bare, &[old.as_str()])
                        .is_some_and(|m| !m.is_empty())
                })
            };
            let slots = || self.world.slots.iter().filter(|s| s.cp == cp);
            slots().any(|s| s.change().is_some() && matches_old(s))
                && !slots().any(|s| match s.change() {
                    Some(_) => s.chosen().is_some_and(|next| {
                        self.memos.atom_matches(
                            atom,
                            next,
                            (&hit.provider.0, &hit.provider.1),
                            self.config,
                        )
                    }),
                    None => matches_old(s),
                })
        });
        hits
    }

    /// The hold for a consumer outside the walk whose recorded pins the plan
    /// would break, when no visible version of it can follow every provider.
    fn hold_of(
        &self,
        installed: &portage_repo::InstalledPackage,
        hits: &[HoldBack],
    ) -> Option<Hold> {
        let holder = (
            installed.category.clone(),
            installed.package.clone(),
            installed.version.clone(),
        );
        let follows = |hit: &HoldBack| {
            portage_repo::holder_follows(portage_repo::HolderFollowArgs {
                repos: self.memos.repos,
                config_root: self.config_root,
                config: self.config,
                root: self.root,
                holder: &holder,
                provider: &hit.provider,
                new_provider: &hit.new,
                with_bdeps: self.memos.with_bdeps,
            })
        };
        if hits.is_empty() || hits.iter().any(follows) {
            return None;
        }
        let mut providers: Vec<(String, String)> =
            hits.iter().map(|h| h.provider.clone()).collect();
        providers.sort();
        providers.dedup();
        Some(Hold {
            consumer: format!("{}/{}-{}", holder.0, holder.1, holder.2),
            atoms: hits.iter().map(|h| h.refusal.atom.clone()).collect(),
            providers,
        })
    }

    /// Whether the kept `installed` consumer at `node` is rebuilt (`Ok(true)`),
    /// left alone (`Ok(false)`), or refused with the reason.
    fn judge(
        &self,
        node: &str,
        installed: &portage_repo::InstalledPackage,
    ) -> Result<bool, Refusal> {
        let key = EntryKey::new(
            installed.category.clone(),
            format!("{}-{}", installed.package, installed.version),
        );
        // Build-time variables bind only a consumer the walk from the world reached.
        let walked = self.world.walked.contains(node);
        let keys: &[&str] = if walked {
            &DEP_KEYS
        } else {
            &OUTSIDE_WALK_KEYS
        };
        let texts: Vec<String> = keys
            .iter()
            .map(|dep| {
                self.db
                    .aux_get(&key, dep)
                    .ok()
                    .flatten()
                    .unwrap_or_default()
            })
            .collect();
        let raw = self.stale_atoms(&texts);
        let runtime: Vec<String> = keys
            .iter()
            .zip(&texts)
            .filter(|(key, _)| OUTSIDE_WALK_KEYS.contains(key))
            .map(|(_, text)| text.clone())
            .collect();
        if raw.is_empty() && !self.names_replaced(&runtime) {
            return Ok(false);
        }
        // A text that does not reduce gives its raw stale atoms and no
        // hold-back atom: the tree ebuild decides.
        let use_flags = recorded_use(&self.db, &key);
        let mut reduced: Vec<String> = Vec::new();
        let mut reduced_runtime: Vec<String> = Vec::new();
        let mut unreduced: Vec<String> = Vec::new();
        for (dep, text) in keys.iter().zip(&texts) {
            if text.trim().is_empty() {
                continue;
            }
            let atoms = reduced_atoms_by(text, &use_flags, &mut |branch| {
                self.end_preference(branch, &use_flags)
            });
            let Some(atoms) = atoms else {
                unreduced.extend(self.stale_atoms(std::slice::from_ref(text)));
                continue;
            };
            if OUTSIDE_WALK_KEYS.contains(dep) {
                reduced_runtime.extend(atoms.iter().cloned());
            }
            reduced.extend(atoms);
        }
        let active: HashSet<&str> = reduced.iter().map(String::as_str).collect();
        let stale: Vec<&String> = raw
            .iter()
            .filter(|tok| {
                unreduced.contains(*tok)
                    || active.contains(
                        portage_dep::evaluate_atom_conditionals(tok, &use_flags)
                            .unwrap_or_else(|| (*tok).clone())
                            .as_str(),
                    )
            })
            .collect();
        let lost = self.lost_pins(installed, &reduced_runtime);
        let Some(first) = stale
            .first()
            .map(|tok| (*tok).clone())
            .or_else(|| lost.first().map(|hit| hit.refusal.atom.clone()))
        else {
            return Ok(false);
        };
        // The version a rebuild installs: the walk's choice, else the best
        // visible ebuild of the installed slot.
        let slot = installed.slot.split('/').next().unwrap_or_default();
        let walk_choice = self
            .world
            .slots
            .iter()
            .find(|s| s.node() == node)
            .and_then(|s| s.chosen())
            .cloned();
        let Some(chosen) = walk_choice.or_else(|| {
            self.memos.best_visible_in_slot(
                &installed.category,
                &installed.package,
                Some(slot),
                self.config,
            )
        }) else {
            // Nothing to build it from: what it records stays as it is.
            let held = !walked && !self.abandoned(node, installed);
            let binding = match lost.first() {
                Some(hit) if held => hit.refusal.clone(),
                _ => refuse(installed, &first, None),
            };
            let hold = held
                .then(|| {
                    let mut hits = lost;
                    hits.extend(self.still_met(installed, &stale));
                    self.hold_of(installed, &hits)
                })
                .flatten();
            return Err(Refusal {
                pin_only: stale.is_empty(),
                hold: hold.map(Box::new),
                binding,
            });
        };
        // A rebuild re-records the chosen ebuild's live dependencies: when
        // its tree no longer names any stale provider, nothing stale is left.
        let providers: Vec<(String, String)> = stale
            .iter()
            .copied()
            .chain(lost.iter().map(|hit| &hit.refusal.atom))
            .filter_map(|tok| {
                portage_repo::parse_dep_atom(tok, "rebuild_naming").map(|a| (a.category, a.package))
            })
            .collect();
        let tree_args = TreeNamesProviderArgs {
            chosen: &chosen,
            category: &installed.category,
            package: &installed.package,
            providers: &providers,
            keys,
            memos: self.memos,
            config: self.config,
        };
        // A pin recorded at build time does not refuse a consumer whose tree
        // ebuild accepts the new provider: building it again drops the pin.
        let hits = if stale.is_empty() {
            lost
        } else {
            self.held_back(installed, &reduced)
        };
        let pinned = !hits.is_empty();
        // A runtime binding this plan breaks needs the rebuild even when the
        // tree no longer names the provider.
        let bound: Vec<&String> = stale
            .iter()
            .copied()
            .filter(|tok| {
                runtime
                    .iter()
                    .any(|text| text.split_whitespace().any(|t| t == tok.as_str()))
            })
            .collect();
        let breaks = !self.still_met(installed, &bound).is_empty();
        let needed = || pinned || breaks || tree_names_provider(tree_args);
        // An abandoned consumer holds nothing: it is built again only when
        // its tree accepts every version the plan chooses.
        if self.abandoned(node, installed) {
            let free = tree_reduced_atoms(tree_args, keys)
                .is_some_and(|atoms| self.held_back(installed, &atoms).is_empty());
            if free {
                return Ok(needed());
            }
            return Err(match hits.into_iter().next() {
                Some(hit) => Refusal {
                    pin_only: stale.is_empty(),
                    ..hit.refusal.into()
                },
                None => {
                    let provider = portage_repo::parse_dep_atom(&first, "rebuild_stale")
                        .and_then(|a| {
                            self.final_provider((&a.category, &a.package, a.slot.as_deref()?))
                        })
                        .map(|(_, cpv)| cpv);
                    refuse(installed, &first, provider).into()
                }
            });
        }
        if pinned {
            let tree = tree_reduced_atoms(tree_args, keys);
            let hold = (!walked).then(|| self.hold_of(installed, &hits)).flatten();
            for hit in hits {
                let waived = tree.as_ref().is_some_and(|atoms| {
                    let on_provider: Vec<String> = atoms
                        .iter()
                        .filter(|tok| {
                            portage_repo::parse_dep_atom(tok, "rebuild_naming").is_some_and(|a| {
                                a.blocker == portage_dep::Blocker::None
                                    && (a.category, a.package) == hit.provider
                            })
                        })
                        .cloned()
                        .collect();
                    portage_repo::provider_atoms_accept(&on_provider, &hit.new)
                });
                if !waived {
                    return Err(Refusal {
                        binding: hit.refusal,
                        hold: hold.map(Box::new),
                        pin_only: false,
                    });
                }
            }
        }
        Ok(needed())
    }
}

/// `cat/pkg:slot` of each kept installed package whose recorded `:slot/sub-slot=`
/// dependency no longer matches the provider version the plan leaves behind (a
/// binding already stale is repaired too). A `:*` dependency never counts.
///
/// A kept package whose recorded runtime pin the plan would break, with no
/// `:=` binding, is judged the same way.
///
/// A stale consumer is rebuilt only when no other recorded atom forbids it. One
/// the walk does not reach is judged by its best visible ebuild and on its
/// runtime variables only; one with no visible ebuild keeps what it records
/// still met, or is refused.
///
/// PMS `dependencies.tex`, `sec:slot-dep`: `:=` binds the consumer to the
/// slot and sub-slot it was built against.
pub(crate) fn slot_operator(
    world: &World,
    (root, config_root): (&std::path::Path, &std::path::Path),
    memos: &Memos,
    config: &Config,
) -> StaleBindings {
    let all = portage_repo::all_installed_packages(root);
    let mut installed = HashMap::new();
    for p in all.iter() {
        let slot = p.slot.split('/').next().unwrap_or_default().to_string();
        installed
            .entry((p.category.clone(), p.package.clone(), slot))
            .or_insert_with(|| p.version.clone());
    }
    let replaced = world
        .slots
        .iter()
        .filter(|s| s.installed.is_some() && s.change().is_some())
        .map(|s| s.cp.clone())
        .collect();
    let scan = Scan {
        replaced,
        world,
        db: portage_vdb::for_root(root),
        installed,
        memos,
        config,
        config_root,
        root,
        kept: OnceCell::new(),
    };
    let mut abandoned = BTreeSet::new();
    let mut abandoned_pins = Vec::new();
    let mut rebuild = BTreeSet::new();
    let mut refused: Vec<RefusedBinding> = Vec::new();
    let mut holdable: Vec<Hold> = Vec::new();
    for (node, installed) in world.kept_of(&all) {
        match scan.judge(&node, &installed) {
            Ok(true) => {
                rebuild.insert(node);
            }
            Ok(false) => {}
            Err(refusal) => {
                if scan.abandoned(&node, &installed) {
                    abandoned.insert(refusal.binding.consumer.clone());
                    if refusal.pin_only {
                        abandoned_pins.push(refusal.binding.clone());
                    }
                }
                holdable.extend(refusal.hold.map(|h| *h));
                refused.push(refusal.binding);
            }
        }
    }
    refused.sort_by(|a, b| (&a.consumer, &a.atom).cmp(&(&b.consumer, &b.atom)));
    refused.dedup_by(|a, b| a.consumer == b.consumer && a.atom == b.atom);
    StaleBindings {
        rebuild,
        refused,
        holdable,
        abandoned,
        abandoned_pins,
    }
}

/// `cat/pkg:slot` of every kept installed package that has a version to
/// install: with everything built, each is built again.
pub(crate) fn every_kept(world: &World, root: &std::path::Path) -> BTreeSet<String> {
    world
        .kept_installed(root)
        .into_iter()
        .filter(|(node, _)| {
            world
                .slots
                .iter()
                .any(|s| s.node() == *node && s.chosen().is_some())
        })
        .map(|(node, _)| node)
        .collect()
}

/// `cat/pkg:slot` of each kept installed package whose recorded `USE`, cut to
/// the `IUSE` of the version kept, differs from the configured one.
///
/// PMS `dependencies.tex`: USE is restricted to `IUSE_EFFECTIVE`.
pub(crate) fn changed_use(
    world: &World,
    root: &std::path::Path,
    config: &Config,
) -> BTreeSet<String> {
    let db = portage_vdb::for_root(root);
    let names = |text: &str| -> BTreeSet<String> {
        text.split_whitespace()
            .map(|f| f.trim_start_matches(['+', '-']).to_string())
            .collect()
    };
    world
        .kept_installed(root)
        .into_iter()
        .filter_map(|(node, installed)| {
            let s = world.slots.iter().find(|s| s.node() == node)?;
            let chosen = s.chosen()?;
            let key = EntryKey::new(
                installed.category.clone(),
                format!("{}-{}", installed.package, installed.version),
            );
            let iuse = names(&chosen.iuse);
            let recorded = db.aux_get(&key, "USE").ok().flatten().unwrap_or_default();
            let recorded: BTreeSet<String> =
                names(&recorded).intersection(&iuse).cloned().collect();
            let (category, package) = s.cp.split_once('/').unwrap_or_default();
            let configured = portage_repo::effective_use_flags(EffectiveUseFlagsArgs {
                config,
                iuse: &chosen.iuse,
                keywords: &chosen.keywords,
                candidate_str: &chosen.match_str(category, package),
                build_id: None,
                category,
                package,
                eapi: &chosen.eapi,
                masked_use: &chosen.masked_use,
                restrict: &chosen.restrict,
                properties: &chosen.properties,
            });
            let configured: BTreeSet<String> = configured
                .iter()
                .filter(|f| iuse.contains(*f))
                .cloned()
                .collect();
            (recorded != configured).then(|| node.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::{Order, testkit::analyse_fixture_with};

    /// PMS `dependencies.tex`: with everything built, every slot `@world`
    /// reaches is a row, so the rows are the reached slots that have a chosen
    /// version; the installed one that is kept is a `Rebuild`.
    #[test]
    fn emptytree_has_a_row_for_every_reached_slot_with_a_version() {
        let installed = [("dev-libs/newpkg-1.0", "0")];
        let world = analyse_fixture_with(&["dev-libs/withdeps"], &installed, |o| {
            o.rebuilds = true;
            o.emptytree = true;
        });
        let reached = world
            .slots
            .iter()
            .filter(|s| world.reached.contains(&s.node()) && s.chosen().is_some())
            .count();
        let rows = world.ordered(&Order::Alpha);
        assert!(reached > 1);
        assert_eq!(rows.len(), reached);
        let kept = rows
            .iter()
            .find(|s| s.cp == "dev-libs/newpkg")
            .copied()
            .unwrap();
        assert_eq!(world.change(kept), Some(crate::Change::Rebuild));
    }
}
