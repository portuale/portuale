//! Slot-conflict text helpers.

use crate::pretend::*;

/// One classified reason a slot-conflicted parent atom rejects the *other*
/// instance's version (`version`/`slot`/`use`). Cuts: the `soname` key
/// (unreachable here), `=*`'s `("version", None)` key (filed under `"eq"`),
/// operator/USE colorization.
/// Portage: dep/slot_collision.py, _prepare_conflict_msg_and_check_for_specificity
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum SlotConflictReason {
    Version(&'static str), // "ge" | "eq" | "le"
    Slot(String),          // the ":slot[/sub]" text, for the caret span
    Use(String),           // the violated flag, for the caret span
    /// Portage's `("AtomArg", None)` key: a bare command-line parent whose
    /// atom is satisfied by every other instance, shown when some other
    /// instance is installed.
    Argument,
}

/// One slot-conflict parent that contributed at least one specific
/// collision reason -- the working row of `get_conflict()`'s per-instance
/// `pulled in by` rendering.
pub(crate) struct ClassifiedParent<'a> {
    pub(crate) parent_cpv: &'a str,
    pub(crate) atom_str: &'a str,
    pub(crate) atom: Atom,
    pub(crate) reasons: Vec<SlotConflictReason>,
    /// The parent's own merge-row kind, read from the settled entries: a
    /// binary parent reads `binary scheduled for merge` like its merge list
    /// row (charter property 5).
    pub(crate) parent_source: portage_repo::CandidateSource,
    /// Portage's `unconditional_use_deps`: at least one `("use", flag)`
    /// reason came from a flag missing from the other's IUSE -- such
    /// parents render before the rest.
    pub(crate) use_unconditional: bool,
    /// Portage's `pkg_use_display(parent, ...)` pairs for this parent.
    pub(crate) use_display: &'a [(String, String)],
}

/// `atom` rendered back to `{op}{cat}/{pkg}-{ver}[-rN][-bid][*]`, optionally with
/// its `:slot[/sub]` -- the two forms Portage builds as
/// `atom.without_use.without_slot` and `atom.without_use`.
/// Portage: dep/slot_collision.py, findAtomForPackage
pub(crate) fn slot_conflict_atom_string(atom: &Atom, include_slot: bool) -> String {
    let mut s = String::new();
    s.push_str(match &atom.operator {
        Operator::EqGlob => "=",
        o => o.as_str(),
    });
    s.push_str(&atom.category);
    s.push('/');
    s.push_str(&atom.package);
    if let Some(v) = &atom.version {
        s.push('-');
        s.push_str(v);
        if let Some(r) = &atom.revision {
            s.push_str("-r");
            s.push_str(r);
        }
        if atom.operator == Operator::EqGlob {
            s.push('*');
        } else if let Some(bid) = &atom.build_id {
            // S2 (review C-1): `=cat/pkg-1.0-2` prints with its build-id, like
            // Portage's `str(atom)`.
            s.push('-');
            s.push_str(bid);
        }
    }
    if include_slot && let Some(slot) = &atom.slot {
        s.push(':');
        s.push_str(slot);
        if let Some(sub) = &atom.sub_slot {
            s.push('/');
            s.push_str(sub);
        }
    }
    s
}

/// One conflicting instance as seen by the collision-reason probes: the
/// `match_from_list` candidate string plus the flag sets USE-deps match
/// against (`other_pkg.iuse`, `_pkg_use_enabled(other_pkg)`).
pub(crate) struct ConflictOther {
    pub(crate) cpv: String,
    pub(crate) iuse: HashSet<String>,
    pub(crate) use_flags: HashSet<String>,
    pub(crate) installed: bool,
}

/// Per-parent `collision_reasons` classification: why `atom` (with USE and
/// slot stripped in turn) fails to match each `other` conflicting instance.
/// Version mismatch wins over slot mismatch wins over USE mismatch.
/// Portage: dep/slot_collision.py, _prepare_conflict_msg_and_check_for_specificity
pub(crate) fn slot_conflict_reasons(
    atom: &Atom,
    others: &[ConflictOther],
) -> (Vec<SlotConflictReason>, bool) {
    let bare = slot_conflict_atom_string(atom, false);
    let no_use = slot_conflict_atom_string(atom, true);
    let mut reasons: Vec<SlotConflictReason> = Vec::new();
    let mut use_unconditional = false;
    for other in others {
        let matches_bare =
            match_from_list(&bare, &[other.cpv.as_str()]).is_some_and(|v| !v.is_empty());
        if !matches_bare {
            let sub = match atom.operator {
                Operator::Ge | Operator::Gt => Some("ge"),
                Operator::Eq | Operator::EqGlob | Operator::Tilde => Some("eq"),
                Operator::Le | Operator::Lt => Some("le"),
                Operator::None => None,
            };
            if let Some(sub) = sub {
                let r = SlotConflictReason::Version(sub);
                if !reasons.contains(&r) {
                    reasons.push(r);
                }
            }
            // A version-mismatched pair skips the slot and USE checks below,
            // even when the operator is `None` and nothing is recorded.
            continue;
        } else if atom.slot.is_some() {
            let matches_no_use =
                match_from_list(&no_use, &[other.cpv.as_str()]).is_some_and(|v| !v.is_empty());
            if !matches_no_use {
                let mut s = String::new();
                if let Some(slot) = &atom.slot {
                    s.push(':');
                    s.push_str(slot);
                }
                if let Some(sub) = &atom.sub_slot {
                    s.push('/');
                    s.push_str(sub);
                }
                let r = SlotConflictReason::Slot(s);
                if !reasons.contains(&r) {
                    reasons.push(r);
                }
                // The USE check below runs only when the slot half matched.
                continue;
            }
        }
        if let Some(use_deps) = &atom.use_deps {
            // `match_from_list` skips USE evaluation against plain-string
            // candidates, so the USE verdict comes from `use_mismatch_flags`
            // alone. (Soname atoms never reach this renderer.)
            let (missing, violated) = use_mismatch_flags(use_deps, &other.use_flags, &other.iuse);
            if !missing.is_empty() {
                use_unconditional = true;
            }
            let mut flags: Vec<String> = missing.into_iter().chain(violated).collect();
            flags.sort();
            for f in flags {
                let r = SlotConflictReason::Use(f);
                if !reasons.contains(&r) {
                    reasons.push(r);
                }
            }
        }
    }
    (reasons, use_unconditional)
}

/// Portage's `highlight_violations` `colored_idx`: the character positions in
/// `atom_str` under the violated operator, version, `:slot`, and/or USE
/// tokens -- the `^` marker line printed beneath a displayed parent atom.
/// Portage: dep/slot_collision.py, highlight_violations
pub(crate) fn slot_conflict_caret_idx(
    atom_str: &str,
    atom: &Atom,
    version_violated: bool,
    slot_violated: bool,
    use_flags: &[String],
) -> std::collections::HashSet<usize> {
    let chars: Vec<char> = atom_str.chars().collect();
    let mut idx: std::collections::HashSet<usize> = std::collections::HashSet::new();

    let mut slot_str = String::new();
    if let Some(slot) = &atom.slot {
        slot_str.push(':');
        slot_str.push_str(slot);
    }
    if let Some(sub) = &atom.sub_slot {
        slot_str.push('/');
        slot_str.push_str(sub);
    }
    match atom.slot_operator {
        Some(SlotOperator::Equals) => slot_str.push('='),
        Some(SlotOperator::Star) => slot_str.push('*'),
        None => {}
    }

    let span = |needle: &str, from_end: bool| -> Option<usize> {
        if needle.is_empty() {
            return None;
        }
        let n: Vec<char> = needle.chars().collect();
        let positions = 0..=chars.len().saturating_sub(n.len());
        let hit = |i: &usize| chars[*i..*i + n.len()] == n[..];
        if from_end {
            positions.rev().find(hit)
        } else {
            positions.into_iter().find(hit)
        }
    };
    let mut mark = |start: usize, len: usize| {
        for i in start..start + len {
            idx.insert(i);
        }
    };

    if version_violated {
        let op_len = match &atom.operator {
            Operator::EqGlob => 1, // "=" (the "*" rides with the version)
            o => o.as_str().chars().count(),
        };
        if op_len > 0 {
            mark(0, op_len);
        }
        let ver_str = atom.version.as_deref().map(|v| {
            let mut s = v.to_string();
            if let Some(r) = &atom.revision {
                s.push_str("-r");
                s.push_str(r);
            }
            if atom.operator == Operator::EqGlob {
                s.push('*');
            }
            s
        });
        if let Some(ver) = &ver_str
            && let Some(start) = span(ver, true)
        {
            mark(start, ver.chars().count());
        }
        if let Some(start) = span(&slot_str, false) {
            mark(start, slot_str.chars().count());
        }
    } else if slot_violated && let Some(start) = span(&slot_str, false) {
        mark(start, slot_str.chars().count());
    }
    if !use_flags.is_empty()
        && let Some(bracket) = chars.iter().position(|&c| c == '[')
        && let Some(close) = chars.iter().position(|&c| c == ']')
        && close > bracket
    {
        // Portage's USE-token branch: mark every `[...]` token whose flag is
        // violated. Each comma-separated piece is located from the cursor,
        // so spaced atoms (`[x, y]`) still mark correctly.
        let inner: String = chars[bracket + 1..close].iter().collect();
        let mut cursor = bracket + 1;
        for piece in inner.split(',') {
            let piece_chars: Vec<char> = piece.chars().collect();
            let start = chars[cursor..]
                .windows(piece_chars.len().max(1))
                .position(|w| w == &piece_chars[..])
                .map(|p| p + cursor);
            if let Some(start) = start {
                let flag = piece
                    .trim()
                    .trim_start_matches(['-', '!'])
                    .trim_end_matches(['=', '?']);
                if use_flags.iter().any(|f| f == flag) {
                    mark(start, piece_chars.len());
                }
                cursor = start + piece_chars.len();
            }
        }
    }
    idx
}

/// Wrap every `idx`-marked char of `text` in `BAD` red (a no-op when color
/// is off) and return the wrapped string plus the marked positions shifted
/// onto it, so carets land on visible text, never inside an escape.
pub(crate) fn colorize_marked_spans(
    text: &str,
    idx: &std::collections::HashSet<usize>,
    color: &Colorizer,
) -> (String, std::collections::HashSet<usize>) {
    let (open, close) = color.wrap_codes("BAD");
    let mut out = String::new();
    let mut shifted = std::collections::HashSet::new();
    for (i, c) in text.chars().enumerate() {
        if idx.contains(&i) {
            out.push_str(&open);
            shifted.insert(out.chars().count());
            out.push(c);
            out.push_str(&close);
        } else {
            out.push(c);
        }
    }
    (out, shifted)
}

/// Arguments of [`slot_conflict_need_rebuild`].
pub(crate) struct SlotConflictNeedRebuildArgs<'a> {
    pub(crate) parent_cpv: &'a str,
    pub(crate) atom: &'a Atom,
    pub(crate) excluded: &'a [String],
    pub(crate) useoldpkg_atoms: &'a [String],
    pub(crate) usepkgonly: bool,
    pub(crate) repos: &'a [portage_repo::RepoConfig],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) installed: &'a std::collections::HashSet<(String, String, String)>,
    pub(crate) config_root: &'a Path,
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
}

/// Portage's `need_rebuild` scan for one shown parent in a `slot` group: when
/// the parent is installed and its atom is a built `cat/pkg:S/SS=` atom,
/// report why it cannot be rebuilt -- `--exclude` / `--useoldpkg-atoms`
/// match, or its ebuild masked/unavailable. Quiet under `--usepkgonly`.
/// `installed` holds every vdb `(cat, pkg, ver)`.
/// Portage: dep/slot_collision.py, need_rebuild
pub(crate) fn slot_conflict_need_rebuild(args: SlotConflictNeedRebuildArgs<'_>) -> Option<String> {
    let SlotConflictNeedRebuildArgs {
        parent_cpv,
        atom,
        excluded,
        useoldpkg_atoms,
        usepkgonly,
        repos,
        config,
        installed,
        config_root,
        categories,
    } = args;
    if atom.slot_operator != Some(SlotOperator::Equals) || atom.sub_slot.is_none() {
        return None;
    }
    let (cp, slot_part) = parent_cpv.split_once(':')?;
    let (ccat, cpkg, cver) = portage_repo::split_cpv(cp)?;
    if !installed.contains(&(ccat.clone(), cpkg.clone(), cver.clone())) {
        return None;
    }
    let slot = slot_part.split('/').next().unwrap_or("");
    let against = if slot.is_empty() {
        format!("{ccat}/{cpkg}-{cver}")
    } else {
        // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
        format!("{ccat}/{cpkg}-{cver}:{slot}")
    };
    if excluded
        .iter()
        .any(|e| match_from_list(e, &[against.as_str()]).is_some_and(|m| !m.is_empty()))
    {
        return Some("matched by --exclude argument".to_string());
    }
    if useoldpkg_atoms
        .iter()
        .any(|e| match_from_list(e, &[against.as_str()]).is_some_and(|m| !m.is_empty()))
    {
        return Some("matched by --useoldpkg-atoms argument".to_string());
    }
    if usepkgonly {
        return None;
    }
    let gate = portage_repo::CategoryGate::new(repos, categories, config_root);
    if !ebuild_visible_at(gate, &ccat, &cpkg, &cver, config) {
        return Some("ebuild is masked or unavailable".to_string());
    }
    None
}

/// Portage's `pkg_use_display(pkg, ...)` return string -- `USE="…"` followed
/// by one ` VAR="…"` per non-hidden `USE_EXPAND` group. Always renders a
/// `USE=` field, even with no flags. Flag colorization is cut.
/// Portage: dep/slot_collision.py, pkg_use_display
pub(crate) fn render_pkg_use_display(disp: &[(String, String)]) -> String {
    let use_body = disp
        .iter()
        .find(|(name, _)| name == "USE")
        .map(|(_, body)| body.as_str())
        .unwrap_or("");
    let mut out = format!("USE=\"{use_body}\"");
    for (name, body) in disp {
        if name != "USE" {
            out.push_str(&format!(" {name}=\"{body}\""));
        }
    }
    out
}

/// The ` for <ROOT>/` that a skipped-update header carries when the node's own
/// root is not `/`. A plain `ROOT != "/"` test, not the running-root rule.
/// Portage: depgraph.py, _show_missed_update_slot_conflicts
pub(crate) fn skipped_header_root_suffix(
    running: bool,
    root: &Path,
    running_root: Option<&Path>,
) -> String {
    let own: Option<&Path> = if running { running_root } else { Some(root) };
    match own.map(crate::remote::shown_root) {
        Some(r) if *r != *Path::new("/") => {
            format!(" for {}/", r.display().to_string().trim_end_matches('/'))
        }
        _ => String::new(),
    }
}

/// The full names of the flags enabled in a package's USE display, with the
/// `USE_EXPAND` groups put back under their prefix.
fn enabled_display_flags(pkg_use: &[(String, String)]) -> HashSet<String> {
    pkg_use
        .iter()
        .flat_map(|(group, flags)| flags.split(' ').map(move |t| (group, t)))
        .filter(|(_, t)| !t.starts_with('-') && !t.starts_with("(-"))
        .map(|(group, t)| display_flag_name(group, t))
        .collect()
}

/// The flag a token of a USE display stands for.
fn display_flag_name(group: &str, token: &str) -> String {
    let bare = token.trim_matches(|c| matches!(c, '(' | ')' | '*' | '%' | '-'));
    if group == "USE" {
        bare.to_string()
    } else {
        format!("{}_{bare}", group.to_ascii_lowercase())
    }
}

/// The ` USE="..."` text of a skipped package's line: only the flags that
/// make one of `atoms` reject it, or empty when none does.
pub(crate) fn skip_conflict_use_display(
    atoms: &[&str],
    pkg_slot: &str,
    pkg_sub_slot: &str,
    pkg_use: &[(String, String)],
    color: &Colorizer,
) -> String {
    let enabled = enabled_display_flags(pkg_use);
    let known: HashSet<String> = pkg_use
        .iter()
        .flat_map(|(group, flags)| flags.split(' ').map(|t| display_flag_name(group, t)))
        .collect();
    let mut wanted: HashSet<&str> = HashSet::new();
    for atom in atoms {
        let (Some(open), Some(close)) = (atom.find('['), atom.rfind(']')) else {
            continue;
        };
        let mut conditional = Vec::new();
        let mut violated = Vec::new();
        for token in atom.get(open + 1..close).unwrap_or("").split(',') {
            let bare = token.trim_start_matches(['!', '-']);
            let name = bare.trim_end_matches(['=', '?']);
            let name = name.split('(').next().unwrap_or(name);
            if token.starts_with('!') || token.ends_with(['=', '?']) {
                conditional.push(name);
            } else if known.contains(name) && enabled.contains(name) == token.starts_with('-') {
                violated.push(name);
            }
        }
        if !violated.is_empty() {
            wanted.extend(violated);
        } else if !skip_conflict_rejects_slot(atom, pkg_slot, pkg_sub_slot) {
            // Only a conditional token can be at fault; show what the package has.
            wanted.extend(conditional);
        }
    }
    let mut out = String::new();
    for (group, flags) in pkg_use {
        let kept: Vec<String> = flags
            .split(' ')
            .filter(|t| wanted.contains(display_flag_name(group, t).as_str()))
            .map(|t| color.c("BAD", t))
            .collect();
        if !kept.is_empty() {
            out.push_str(&format!(" {group}=\"{}\"", kept.join(" ")));
        }
    }
    out
}

/// Whether `atom` names a slot or sub-slot the package does not have.
pub(crate) fn skip_conflict_rejects_slot(atom: &str, pkg_slot: &str, pkg_sub_slot: &str) -> bool {
    portage_dep::parse_atom(atom).is_some_and(|a| {
        a.slot.as_deref().is_some_and(|s| s != pkg_slot)
            || a.sub_slot.as_deref().is_some_and(|s| s != pkg_sub_slot)
    })
}

/// The parts of a rejecting atom the missed package does not satisfy, marked
/// with `^`: operator chars plus version, a `:slot[/sub-slot][op]` span, and
/// `[flag]` tokens. The caller colors those parts of the atom.
/// Portage: resolver/output.py, format_unmatched_atom
pub(crate) fn skip_conflict_caret_line(
    atom: &str,
    pkg_slot: &str,
    pkg_sub_slot: &str,
    highlight_version: bool,
    pkg_use: &[(String, String)],
) -> String {
    // Collect spans first, then render once: spans may abut, so incremental
    // rendering would misplace the later one.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let op_len: usize = atom
        .chars()
        .take_while(|c| matches!(c, '=' | '<' | '>' | '~' | '!'))
        .map(|c| c.len_utf8())
        .sum();
    if op_len > 0 && highlight_version {
        spans.push((0, op_len));
    }
    let parsed = portage_dep::parse_atom(atom);
    if highlight_version && let Some(ver) = parsed.as_ref().and_then(|a| a.version.clone()) {
        // Last occurrence: a package name itself may hold digits (`foo-2-bar-1.0`).
        if let Some(start) = atom.rfind(ver.as_str()) {
            // The `*` of an `=...*` atom rides with the version (Portage `op == "=*"`).
            let glob = usize::from(
                parsed
                    .as_ref()
                    .is_some_and(|a| a.operator == portage_dep::Operator::EqGlob),
            );
            spans.push((start, start + ver.len() + glob));
        }
    }
    // The span covers `:slot`, the `/sub-slot` half, and a trailing operator.
    if let Some(a) = parsed.as_ref()
        && skip_conflict_rejects_slot(atom, pkg_slot, pkg_sub_slot)
        && let Some(slot) = a.slot.as_deref()
    {
        let mut slot_str = format!(":{slot}");
        if let Some(sub) = a.sub_slot.as_deref() {
            slot_str.push('/');
            slot_str.push_str(sub);
        }
        match a.slot_operator {
            Some(portage_dep::SlotOperator::Star) => slot_str.push('*'),
            Some(portage_dep::SlotOperator::Equals) => slot_str.push('='),
            None => {}
        }
        if let Some(start) = atom.find(slot_str.as_str()) {
            spans.push((start, start + slot_str.len()));
        }
    }
    // A `[flag]` / `[-flag]` token the missed package does not satisfy.
    // Portage: resolver/output.py, format_unmatched_atom (`highlight_use`)
    if let (Some(open), Some(close)) = (atom.find('['), atom.rfind(']'))
        && open < close
    {
        let enabled = enabled_display_flags(pkg_use);
        let mut at = open + 1;
        for token in atom[open + 1..close].split(',') {
            let bare = token.trim_end_matches(['=', '?']);
            let (disabled, name) = match bare.strip_prefix('-') {
                Some(n) => (true, n),
                None => (false, bare),
            };
            let name = name.split('(').next().unwrap_or(name);
            let plain = !token.starts_with('!') && !token.ends_with(['=', '?']);
            if plain && enabled.contains(name) == disabled {
                spans.push((at, at + token.len()));
            }
            at += token.len() + 1;
        }
    }
    // The marker has the atom's own length: blanks pad it past the last `^`.
    let end = atom.len();
    let mut line = String::new();
    for i in 0..end {
        if spans.iter().any(|(s, e)| *s <= i && i < *e) {
            line.push('^');
        } else {
            line.push(' ');
        }
    }
    line
}

/// Arguments of [`slot_conflict_explanation`].
pub(crate) struct SlotConflictExplanationArgs<'a> {
    pub(crate) solutions: &'a portage_repo::SlotConflictSolutions,
    /// A displayed package parent was rejected for its version or slot.
    pub(crate) is_a_version_conflict: bool,
    /// Some conflicting instance has parents but none to show.
    pub(crate) conflict_is_unspecific: bool,
    /// Both `--newuse` and `--update` were given.
    pub(crate) newuse_and_update: bool,
    pub(crate) color: &'a Colorizer,
}

/// The text the slot-conflict handler adds after the conflict block, or
/// `None` when it has nothing to say.
// Portage: resolver/slot_collision.py, get_explanation
pub(crate) fn slot_conflict_explanation(args: SlotConflictExplanationArgs<'_>) -> Option<String> {
    let SlotConflictExplanationArgs {
        solutions,
        is_a_version_conflict,
        conflict_is_unspecific,
        newuse_and_update,
        color,
    } = args;
    if is_a_version_conflict {
        return None;
    }
    if conflict_is_unspecific && !newuse_and_update {
        return Some(
            "!!! Enabling --newuse and --update might solve this conflict.\n\
             !!! If not, it might help emerge to give a more specific suggestion.\n\n"
                .to_string(),
        );
    }
    if solutions.solution_count == 0 {
        return None;
    }
    let slot_noun = if solutions.conflict_count == 1 {
        "this slot collision"
    } else {
        "these slot collisions"
    };
    let mut msg = format!("It might be possible to solve {slot_noun}\n");
    // The header counts solutions, the body counts the minimised changes.
    if solutions.solution_count == 1 {
        msg.push_str("by applying all of the following changes:\n");
    } else {
        msg.push_str("by applying one of the following solutions:\n");
    }
    let print_change = |change: &[portage_repo::UseChange], indent: &str| -> String {
        let mut out = String::new();
        for pkg in change {
            let flags: Vec<String> = pkg
                .flags
                .iter()
                .map(|(flag, on)| {
                    if *on {
                        color.c("red", &format!("+{flag}"))
                    } else {
                        color.c("blue", &format!("-{flag}"))
                    }
                })
                .collect();
            out.push_str(&format!(
                "{indent}- {} (Change USE: {})\n",
                pkg.cpv,
                flags.join(" ")
            ));
        }
        out.push('\n');
        out
    };
    if let [only] = solutions.changes.as_slice() {
        msg.push_str(&print_change(only, "   "));
    } else {
        for change in &solutions.changes {
            msg.push_str("  Solution: Apply all of:\n");
            msg.push_str(&print_change(change, "     "));
        }
    }
    Some(msg)
}
