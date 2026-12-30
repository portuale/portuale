//! `mrg --plan-world[=update|emptytree] [--sort alpha|depend|resolver]`: what
//! `emerge -uDNp @world` (or, with `emptytree`, `emerge -pe @world`) would
//! install, worked out by `portage-world` instead of the resolver. One row per
//! slot whose best visible version is not the installed one, and an `R` row for
//! a kept package whose recorded `:slot/sub-slot=` dependency the plan breaks or
//! that is already stale. A stale binding the plan cannot repair is named on
//! stderr instead of gaining a row. A blocker of a planned row unmerges the
//! installed package it matches, with the consumers a depclean would remove
//! anyway (`[uninstall]` rows), or moves the owner to an older version, or
//! refuses the plan. It sees no `REQUIRED_USE`;
//! `--sort resolver` shows the resolver's own order for the same rows. `--sort
//! depend` puts a package after what it needs (PMS 8.1); a cycle with no
//! cuttable edge is reported, except the charter 2a bootstrap: one row per slot
//! plus a boot row (reduced USE, marked) when a single flag breaks the cycle.

use crate::pretend::json::json_string as q;
use clap::ArgMatches;
use portage_repo::InstalledPackage;
use portage_use_reduce::BootstrapUse;
use portage_world::{Change, Order, PlanRow, SlotSet, World};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::process::{Command, ExitCode};

/// Prints the rows and returns 0, or 2 when the tree cannot be read or the
/// resolver order cannot be had.
pub(crate) fn run(matches: &ArgMatches) -> ExitCode {
    let (mut opts, future) = match crate::check_world::options(matches, "plan-world") {
        Ok(setup) => setup,
        Err(code) => return code,
    };
    let mode = match Mode::from_arg(matches) {
        Ok(mode) => mode,
        Err(message) => {
            eprintln!("plan-world: {message}");
            return ExitCode::from(2);
        }
    };
    opts.rebuilds = true;
    opts.newuse = future.on("plan-world-newuse");
    opts.emptytree = mode == Mode::Emptytree;
    opts.with_bdeps |= opts.emptytree;
    let sort = matches
        .get_one::<String>("sort")
        .map_or("alpha", String::as_str);
    let (root, config_root) = (opts.root.clone(), opts.config_root.clone());
    let blocked = match portage_world::analyse_with_blockers(&opts) {
        Ok(plan) => plan,
        Err(message) => {
            eprintln!("plan-world: {message}");
            return ExitCode::from(2);
        }
    };
    // A blocker whose removal leaves an installed package unmet that a depclean
    // keeps, with no older owner to take: refuse, and print no rows.
    if let Some(message) = &blocked.refusal {
        eprintln!("{message}");
        return ExitCode::from(1);
    }
    let removals = blocked.removals;
    let world = blocked.world;
    // A package the user names has no version that lives with a held
    // provider: refuse, and print no rows.
    if !world.hold_refusals.is_empty() {
        for r in &world.hold_refusals {
            eprintln!("{}", hold_line(r));
        }
        return ExitCode::from(1);
    }
    let ranks;
    let order = match sort {
        "depend" => Order::Depend,
        "resolver" => match resolver_ranks(&world, &root, &config_root) {
            Ok(r) => {
                ranks = r;
                Order::Rank(&ranks)
            }
            Err(message) => {
                eprintln!("plan-world: {message}");
                return ExitCode::from(2);
            }
        },
        _ => Order::Alpha,
    };
    // Charter 2a: a build dependency is installed before the package that
    // needs it. The plan checks its own order for that, moves a build
    // dependency earlier when that is legal, and reports what is still late;
    // a bootstrap row (one USE-flag reduction that breaks a real build
    // cycle) is announced.
    let plan = world.build_plan(&order);
    if let Some(line) = bootstrap_line(&world, &plan) {
        eprintln!("{line}");
    }
    let plan = match portage_world::avoid_late_needs(&world, plan, &root, &config_root) {
        Ok((plan, needs)) => {
            needs
                .iter()
                .for_each(|need| eprintln!("{}", late_need_line(need)));
            plan
        }
        Err(message) => {
            eprintln!("plan-world: build order not checked: {message}");
            world.build_plan(&order)
        }
    };
    let final_rows = plan.rows;
    if matches.get_flag("json") {
        println!("{}", plan_json(&world, &final_rows, &removals, &root));
    } else {
        for row in &final_rows {
            println!("{}", text_row(&world, row));
        }
        for gone in &removals {
            println!("{}", uninstall_row(gone));
        }
    }
    let mut slots: BTreeSet<String> = BTreeSet::new();
    for row in &final_rows {
        slots.insert(row.slot.node());
    }
    let boot_rows = final_rows.iter().filter(|r| r.bootstrap.is_some()).count();
    let unread = match world.unreadable.len() {
        0 => String::new(),
        n => format!(", {n} not read"),
    };
    eprintln!(
        "plan-world: {} to install ({} builds including {boot_rows} bootstrap), order {sort}{unread}",
        slots.len(),
        final_rows.len()
    );
    eprintln!("{}", not_checked(mode, opts.newuse));
    if let Some(line) = refused_line(&world) {
        eprintln!("{line}");
    }
    for r in &world.left_out {
        eprintln!(
            "{}",
            portage_repo::left_out_message(&r.dropped, &r.consumer, &r.provider)
        );
    }
    for p in &world.passed_over {
        eprintln!("{}", passed_over_line(p));
    }
    for consumer in &world.abandoned {
        eprintln!(
            "plan-world: nothing needs {consumer}, so it holds nothing back; emerge --depclean removes it"
        );
    }
    for held in world.held_by_rebuilds() {
        eprintln!("{}", held_line(&held));
        if let Some(line) = unmerge_line(&held) {
            eprintln!("{line}");
        }
    }
    ExitCode::SUCCESS
}

/// The message for a package no version of which lives with a held provider.
fn hold_line(r: &portage_world::HoldRefusal) -> String {
    portage_repo::hold_message(&r.dropped, &r.consumer, &r.provider)
}

/// The line for a version the plan passes over, and why.
fn passed_over_line(p: &portage_world::PassedOver) -> String {
    let (cpv, needs, consumer) = (&p.cpv, &p.needs, &p.consumer);
    if p.held {
        format!("plan-world: not {cpv}: it needs a {needs} that {consumer} does not accept")
    } else {
        format!("plan-world: not {cpv}: it needs {needs}, left out because of {consumer}")
    }
}

/// The line naming the build cycle a bootstrap row breaks, when the plan has one.
fn bootstrap_line(world: &World, plan: &portage_world::BuildPlan<'_>) -> Option<String> {
    let boot = plan
        .bootstrap
        .filter(|_| plan.rows.iter().any(|r| r.bootstrap.is_some()))?;
    let reduction = format!(
        "USE=\"-{}\" {} temporary — will be rebuilt with the declared USE",
        boot.flag, boot.node
    );
    Some(match world.bootstrap_cycle() {
        Some(path) => format!(
            "plan-world: build cycle: {} broken by a bootstrap: {reduction}",
            path.join(" -> ")
        ),
        None => format!("plan-world: bootstrap with {reduction}"),
    })
}

/// The line for a build dependency the produced order has not met when its
/// package is built.
fn late_need_line(need: &portage_world::LateNeed) -> String {
    let built = format!(
        "this order builds {} before its build dependency \"{}\", merged later",
        need.row, need.atom
    );
    let Some(path) = &need.path else {
        return format!(
            "plan-world: {built}; no build cycle joins them, so the order itself is wrong"
        );
    };
    let fix = "(disable a USE flag on one of these packages to break the cycle)";
    let stale = need.moved_binding.as_ref().map_or_else(String::new, |(installed, sub)| {
        format!(
            "; the installed {installed} meets it, but this plan replaces it with sub-slot {sub}, so {}'s binding would go stale",
            need.row
        )
    });
    format!(
        "plan-world: build cycle: {}; {built}{stale} {fix}",
        path.join(" -> ")
    )
}

/// Which plan `--plan-world` works out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// What `emerge -uDNp @world` would change.
    Update,
    /// Every slot `@world` reaches, as `emerge -pe @world` lists them.
    Emptytree,
}

impl Mode {
    /// The mode named by `--plan-world[=mode]`.
    fn from_arg(matches: &ArgMatches) -> Result<Mode, String> {
        match matches.get_one::<String>("plan_world").map(String::as_str) {
            Some("update") => Ok(Mode::Update),
            Some("emptytree") => Ok(Mode::Emptytree),
            other => Err(format!(
                "--plan-world={}: the modes are `update` and `emptytree`",
                other.unwrap_or_default()
            )),
        }
    }

    /// The `mrg` command that gives the full plan for this mode.
    fn full_plan(self) -> &'static str {
        match self {
            Mode::Update => "mrg -puDN @world",
            Mode::Emptytree => "mrg -pe @world",
        }
    }
}

/// The second summary line: what the plan did not look at, and the command
/// that does. A changed USE only needs naming for `update`: `emptytree`
/// builds everything anyway.
fn not_checked(mode: Mode, newuse: bool) -> String {
    let use_rebuilds = if mode == Mode::Update && !newuse {
        ", USE rebuilds"
    } else {
        ""
    };
    format!(
        "not checked: REQUIRED_USE, slot conflicts{use_rebuilds}; run '{}' for the full plan",
        mode.full_plan()
    )
}

/// The plan as the one-line document `emerge -pv --json` prints and the
/// health checker reads: the rows as `entries` in order, and every
/// installed package they do not replace as `kept` (the checker reads their
/// dependencies from the VDB).
fn plan_json(
    world: &World,
    rows: &[PlanRow<'_>],
    removals: &[InstalledPackage],
    root: &Path,
) -> String {
    let mut entries: Vec<String> = rows
        .iter()
        .enumerate()
        .filter_map(|(order, row)| entry_json(world, row.slot, order, row.bootstrap.as_ref()))
        .collect();
    let first = entries.len();
    entries.extend(removals.iter().enumerate().map(|(i, gone)| {
        format!(
            "{{\"category\":{},\"package\":{},\"version\":{},\"slot\":{},\"outcome\":\"uninstall\",\"merge_order\":{},\"source\":\"ebuild\"}}",
            q(&gone.category),
            q(&gone.package),
            q(&gone.version),
            q(main_slot(&gone.slot)),
            first + i
        )
    }));
    let gone_cpvs: BTreeSet<String> = removals.iter().map(InstalledPackage::cpv).collect();
    let kept: Vec<String> = world
        .kept_installed(root)
        .iter()
        .filter(|(_, p)| !gone_cpvs.contains(&p.cpv()))
        .map(|(_, p)| {
            format!(
                "{{\"category\":{},\"package\":{},\"version\":{},\"slot\":{}}}",
                q(&p.category),
                q(&p.package),
                q(&p.version),
                q(&p.slot)
            )
        })
        .collect();
    let stale: Vec<String> = world
        .refused
        .iter()
        .map(|r| {
            let provider = r.provider.as_deref().map_or("null".to_string(), q);
            format!(
                "{{\"consumer\":{},\"atom\":{},\"provider\":{},\"reason\":{}}}",
                q(&r.consumer),
                q(&r.atom),
                provider,
                q(&refusal_reason(r))
            )
        })
        .collect();
    // The checker reads `entries` and `kept`; `stale-bindings` rides along
    // only when a binding is actually unrepaired, so output without one is
    // byte-identical to a plan that never knew the field.
    let stale = if stale.is_empty() {
        String::new()
    } else {
        format!("\"stale-bindings\":[{}],", stale.join(","))
    };
    let left_out: Vec<String> = world
        .left_out
        .iter()
        .map(|r| {
            format!(
                "{{\"package\":{},\"consumer\":{},\"provider\":{}}}",
                q(&r.dropped),
                q(&r.consumer),
                q(&r.provider)
            )
        })
        .collect();
    let left_out = if left_out.is_empty() {
        String::new()
    } else {
        format!("\"left-out\":[{}],", left_out.join(","))
    };
    let passed_over: Vec<String> = world
        .passed_over
        .iter()
        .map(|p| {
            format!(
                "{{\"package\":{},\"needs\":{},\"consumer\":{},\"held\":{}}}",
                q(&p.cpv),
                q(&p.needs),
                q(&p.consumer),
                p.held
            )
        })
        .collect();
    let passed_over = if passed_over.is_empty() {
        String::new()
    } else {
        format!("\"passed-over\":[{}],", passed_over.join(","))
    };
    format!(
        "{{\"entries\":[{}],\"kept\":[{}],{}{left_out}{passed_over}\"request\":[\"@world\"],\"aborted\":null}}",
        entries.join(","),
        kept.join(","),
        stale
    )
}

/// `[uninstall     ] cat/pkg-ver:slot`: an installed package the plan unmerges.
fn uninstall_row(gone: &InstalledPackage) -> String {
    format!(
        // match-str-ok: a display row (cat/pkg-ver:slot), not a match string
        "[uninstall     ] {}/{}-{}:{}",
        gone.category,
        gone.package,
        gone.version,
        main_slot(&gone.slot)
    )
}

/// The main slot of a `SLOT/SUBSLOT` string.
fn main_slot(slot: &str) -> &str {
    slot.split('/').next().unwrap_or_default()
}

/// One `entries` object of [`plan_json`]; `None` for a slot with no chosen
/// version (it has no row either). One entry per row, in row order; a
/// rebuilt slot is one row like any other. The boot row carries the
/// `bootstrap` marker and the reduced USE; every other row is unchanged.
fn entry_json(
    world: &World,
    slot: &SlotSet,
    order: usize,
    bootstrap: Option<&BootstrapUse>,
) -> Option<String> {
    let chosen = slot.chosen()?;
    let (category, package) = slot.cp.split_once('/')?;
    let (outcome, from) = match (world.change(slot)?, slot.installed.as_deref()) {
        (Change::New, _) => ("new", None),
        (Change::Rebuild, _) => ("reinstall", None),
        (Change::Upgrade, have) => ("upgrade", have),
        (Change::Downgrade, have) => ("downgrade", have),
    };
    let mut fields = vec![
        format!("\"category\":{}", q(category)),
        format!("\"package\":{}", q(package)),
        format!("\"version\":{}", q(&chosen.version)),
        format!("\"slot\":{}", q(&slot.slot)),
        format!("\"sub_slot\":{}", q(&chosen.sub_slot)),
        format!("\"outcome\":{}", q(outcome)),
        format!("\"merge_order\":{order}"),
        "\"source\":\"ebuild\"".to_string(),
    ];
    if let Some(boot) = bootstrap {
        fields.push("\"bootstrap\":true".to_string());
        fields.push(format!(
            "\"reduced_use\":[{}]",
            q(&format!("-{}", boot.reduced_flag))
        ));
    }
    if let Some(from) = from {
        fields.push(format!("\"from_version\":{}", q(from)));
    }
    let pf = format!("{package}-{}", chosen.version);
    if let Ok(metadata) = portage_repo::repo_aux_metadata(&chosen.repo_location, category, &pf) {
        let mut use_flags: BTreeSet<String> = world
            .planned_use
            .get(&slot.node())
            .cloned()
            .unwrap_or_default();
        if let Some(boot) = bootstrap {
            use_flags.remove(&boot.reduced_flag);
        }
        let input = portage_repo::DepInput {
            metadata,
            use_flags: use_flags.into_iter().collect(),
        };
        fields.extend(crate::pretend::json::dep_input_fields(&input));
    }
    Some(format!("{{{}}}", fields.join(",")))
}

/// Why one stale slot-operator binding stays unrepaired: the recorded atom
/// names a provider version the plan leaves behind, or the consumer has no
/// visible ebuild in its installed slot.
fn refusal_reason(refusal: &portage_world::RefusedBinding) -> String {
    match &refusal.provider {
        Some(provider) => format!("not satisfied by {provider}"),
        None => "no visible ebuild".to_string(),
    }
}

/// The property-5 line for the stale bindings the plan does not repair, each
/// named once with its atom and reason. `None` means byte-identical output.
/// An abandoned consumer with only a version pin has no such binding: the
/// line that says nothing needs it is enough.
fn refused_line(world: &World) -> Option<String> {
    let parts: Vec<String> = world
        .refused
        .iter()
        .filter(|r| !world.abandoned_pins.contains(r))
        .map(|r| match &r.provider {
            Some(provider) => format!("{} ({} not satisfied by {provider})", r.consumer, r.atom),
            None => format!("{} ({}, no visible ebuild)", r.consumer, r.atom),
        })
        .collect();
    (!parts.is_empty()).then(|| {
        format!(
            "plan-world: {} stale slot-operator binding(s) not rebuilt: {}",
            parts.len(),
            parts.join(", ")
        )
    })
}

/// The property-5 line for a package kept below its newest version by a
/// consumer outside the walk: one the plan rebuilds (its tree dependencies)
/// or one it keeps (its recorded dependencies).
fn held_line(held: &portage_world::HeldByRebuild) -> String {
    let by: Vec<String> = [
        (&held.consumers, "which the plan rebuilds"),
        (&held.kept, "which the plan keeps"),
    ]
    .into_iter()
    .filter(|(names, _)| !names.is_empty())
    .map(|(names, why)| format!("{}, {why}", names.join(", ")))
    .collect();
    format!(
        "plan-world: {} stays at {}, not {}: {} required by {}",
        held.slot,
        held.chosen,
        held.newest,
        held.atoms.join(", "),
        by.join("; ")
    )
}

/// The line naming the one action that lets a held provider move: unmerge the
/// consumers the plan keeps. `None` when the plan rebuilds every holder.
fn unmerge_line(held: &portage_world::HeldByRebuild) -> Option<String> {
    let names: Vec<String> = held
        .kept
        .iter()
        .filter_map(|c| portage_repo::split_cpv(c))
        .map(|(cat, pkg, _)| format!("{cat}/{pkg}"))
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "plan-world: to let {} move: emerge --unmerge {}",
            held.slot,
            names.join(" ")
        )
    })
}

/// `[ebuild  N     ] cat/pkg-ver:slot`, with the installed version of an
/// upgrade or downgrade after it. The boot row carries the
/// `(bootstrap: … temporary …)` suffix (property 5: the user is told);
/// every other row is unchanged.
fn text_row(world: &World, row: &PlanRow<'_>) -> String {
    let slot = row.slot;
    let Some(chosen) = slot.chosen() else {
        return String::new();
    };
    let (mark, old) = match (world.change(slot), slot.installed.as_deref()) {
        (Some(Change::New), _) => ("  N     ", String::new()),
        (Some(Change::Rebuild), _) => ("   R    ", String::new()),
        (Some(Change::Upgrade), Some(have)) => ("     U  ", format!(" [{have}]")),
        (_, Some(have)) => ("      D ", format!(" [{have}]")),
        _ => ("        ", String::new()),
    };
    let suffix = match &row.bootstrap {
        Some(boot) => format!(
            " (bootstrap: USE=\"-{}\" temporary — will be rebuilt with the declared USE)",
            boot.reduced_flag
        ),
        None => String::new(),
    };
    format!(
        // match-str-ok: a display row (cat/pkg-ver:slot), not a match string
        "[ebuild{mark}] {}-{}:{}{old}{suffix}",
        slot.cp, chosen.version, slot.slot
    )
}

/// The position of each slot of `world` in the resolver's merge list for
/// `-puDN @world`, by running the resolver as a child process: it is slow
/// (seconds to a minute) and this program must not link its state.
fn resolver_ranks(
    world: &World,
    root: &std::path::Path,
    config_root: &std::path::Path,
) -> Result<HashMap<String, usize>, String> {
    let out = Command::new(crate::self_exe::self_exe())
        .args([
            "emerge",
            "--pretend",
            "--update",
            "--deep",
            "--newuse",
            "--getbinpkg=n",
            "--color",
            "n",
            "@world",
        ])
        .env("ROOT", root)
        .env("PORTAGE_CONFIGROOT", config_root)
        .output()
        .map_err(|e| format!("cannot run the resolver: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let by_row = parse_plan_rows(&text);
    if by_row.is_empty() && !out.status.success() {
        return Err(format!(
            "the resolver failed (exit {}):\n{}",
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let mut ranks = HashMap::new();
    for slot in &world.slots {
        let rank = by_row.get(&slot.node()).or_else(|| by_row.get(&slot.cp));
        if let Some(rank) = rank {
            ranks.insert(slot.node(), *rank);
        }
    }
    Ok(ranks)
}

/// `cat/pkg:slot` (or just `cat/pkg` when the row names no slot) -> its
/// position among the `[ebuild`/`[binary` rows of a plan.
fn parse_plan_rows(text: &str) -> HashMap<String, usize> {
    let mut rows = HashMap::new();
    for line in text.lines() {
        let Some(rest) = line
            .strip_prefix("[ebuild")
            .or_else(|| line.strip_prefix("[binary"))
        else {
            continue;
        };
        let Some((_, rest)) = rest.split_once("] ") else {
            continue;
        };
        let token = rest.split_whitespace().next().unwrap_or_default();
        let token = token.split("::").next().unwrap_or(token);
        let (cpv, slot) = match token.split_once(':') {
            Some((cpv, slot)) => (cpv, slot.split('/').next()),
            None => (token, None),
        };
        let Some((category, pf)) = cpv.split_once('/') else {
            continue;
        };
        let Some((package, _version)) = portage_repo::split_pf(pf) else {
            continue;
        };
        let key = match slot {
            Some(slot) => format!("{category}/{package}:{slot}"),
            None => format!("{category}/{package}"),
        };
        let next = rows.len();
        rows.entry(key).or_insert(next);
    }
    rows
}

#[cfg(test)]
mod tests;
