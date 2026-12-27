//! `--list-sets` and `--search`.

use crate::pretend::*;

/// Every defined package-set name, sorted, one per line: the built-in
/// names plus every file under `<config_root>/etc/portage/sets/`.
/// Portage: _emerge/actions.py
pub(crate) fn run_list_sets(config_root: &Path) -> ExitCode {
    let mut names = defined_set_names(config_root);
    names.sort();
    names.dedup();
    for name in names {
        println!("{name}");
    }
    ExitCode::SUCCESS
}

/// The defined package-set names -- see `run_list_sets`. Also used by
/// `run_search`'s own set-name matching.
pub(crate) fn defined_set_names(config_root: &Path) -> Vec<String> {
    let default_conf = crate::ebuild_phases::package_sets_conf();
    portage_world::defined_set_names_with_default(config_root, default_conf.as_deref())
}

/// Where search looks, and how it prints.
#[derive(Clone, Copy)]
pub(crate) struct SearchContext<'a> {
    pub(crate) repos: &'a [portage_repo::RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) config: &'a Config,
    pub(crate) color: &'a Colorizer,
}

/// Arguments of [`run_search`].
pub(crate) struct RunSearchArgs<'a> {
    pub(crate) context: SearchContext<'a>,
    pub(crate) terms: &'a [&'a str],
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
    pub(crate) searchdesc: bool,
    pub(crate) verbose: bool,
    pub(crate) matching: SearchMatching,
}

/// How a search term may match a name.
#[derive(Clone, Copy)]
pub(crate) struct SearchMatching {
    /// Accept near-misses.
    pub(crate) fuzzy: bool,
    /// Treat a term that looks like a regular expression as one.
    pub(crate) regex_auto: bool,
    /// How alike a near-miss has to be, in percent.
    pub(crate) similarity: f64,
}

/// One search term, ready to be matched.
struct SearchTerm<'a> {
    key: &'a str,
    /// Match whole `category/package` names instead of the last part.
    with_category: bool,
    regex: Option<regex::Regex>,
    /// The least similarity of a near-miss, 0 to 1.
    cutoff: Option<f64>,
}

impl<'a> SearchTerm<'a> {
    /// `%` forces a regular expression, `@` a match with the category.
    // Portage: _emerge/search.py
    fn new(term: &'a str, matching: SearchMatching) -> Self {
        let (key, forced_regex) = match term.strip_prefix('%') {
            Some(rest) => (rest, true),
            None => (term, false),
        };
        let (key, forced_category) = match key.strip_prefix('@') {
            Some(rest) => (rest, true),
            None => (key, false),
        };
        let looks_regex =
            key.contains(['^', '$', '*', '[', ']', '{', '}', '|', '?']) || key.contains(".+");
        let regex = (forced_regex || (matching.regex_auto && looks_regex))
            .then(|| {
                regex::RegexBuilder::new(key)
                    .case_insensitive(true)
                    .build()
                    .ok()
            })
            .flatten();
        let cutoff = (matching.fuzzy && regex.is_none()).then_some(matching.similarity / 100.0);
        Self {
            key,
            with_category: forced_category || key.contains('/'),
            regex,
            cutoff,
        }
    }

    /// Whether `text` holds the term.
    fn found_in(&self, text: &str) -> bool {
        match &self.regex {
            Some(regex) => regex.is_match(text),
            None => text.to_lowercase().contains(&self.key.to_lowercase()),
        }
    }

    /// The part of `name` the term is compared with.
    fn compared<'n>(&self, name: &'n str) -> &'n str {
        match name.rsplit_once('/') {
            Some((_, last)) if !self.with_category => last,
            _ => name,
        }
    }

    /// Whether `name` looks like the term. Category and package are scored
    /// apart, and both have to pass.
    // Portage: _emerge/search.py, fuzzy_search_part
    fn resembles(&self, name: &str) -> bool {
        self.cutoff.is_some_and(|cutoff| {
            self.key
                .splitn(2, '/')
                .zip(name.splitn(2, '/'))
                .all(|(k, n)| difflib::ratio(&n.to_lowercase(), &k.to_lowercase()) >= cutoff)
        })
    }
}

/// `--search`: the packages and sets whose name matches each term, and with
/// `-S` the packages whose description does. Binary packages, the search
/// index and the size of the files are not covered.
// Portage: _emerge/actions.py, action_search; _emerge/search.py
pub(crate) fn run_search(args: RunSearchArgs<'_>) -> ExitCode {
    let RunSearchArgs {
        context,
        terms,
        categories,
        searchdesc,
        verbose,
        matching,
    } = args;
    if terms.is_empty() {
        println!("emerge: no search terms provided.");
        return ExitCode::SUCCESS;
    }
    let all_cp = portage_repo::all_cp(context.repos, &categories.set);
    let mut set_names = defined_set_names(&config_root_from_env());
    set_names.sort();
    for term in terms {
        let term = SearchTerm::new(term, matching);
        let sets: Vec<&String> = set_names
            .iter()
            .filter(|name| term.found_in(term.compared(name)))
            .collect();
        let hits: Vec<SearchHit> = all_cp
            .iter()
            .filter_map(|cp| {
                let name = term.compared(cp);
                if term.found_in(name) || term.resembles(name) {
                    return SearchHit::find(context, cp);
                }
                let hit = searchdesc.then(|| SearchHit::find(context, cp)).flatten()?;
                term.found_in(hit.metadata("DESCRIPTION")).then_some(hit)
            })
            .collect();

        print!("Searching...\n\n");
        print_results_header(term.key, context.color);
        for name in &sets {
            println!(
                "{}  {}",
                context.color.c("GOOD", "*"),
                context.color.c("bold", name)
            );
        }
        for hit in &hits {
            hit.print(context, verbose);
        }
        print_results_footer(sets.len() + hits.len(), context.color);
    }
    ExitCode::SUCCESS
}

fn print_results_header(key: &str, color: &Colorizer) {
    print!(
        "\x08\x08  \n[ Results for search key : {} ]\n",
        color.c("bold", key)
    );
}

fn print_results_footer(found: usize, color: &Colorizer) {
    println!(
        "[ Applications found : {} ]\n",
        color.c("bold", &found.to_string())
    );
}

/// One package of a search result.
struct SearchHit {
    category: String,
    package: String,
    /// The best version the configuration accepts, or the best of all.
    best: portage_repo::Candidate,
    /// No version is accepted.
    masked: bool,
    metadata: std::sync::Arc<HashMap<String, String>>,
}

impl SearchHit {
    fn find(context: SearchContext<'_>, cp: &str) -> Option<Self> {
        let (category, package) = cp.split_once('/')?;
        let candidates = portage_repo::list_candidates(context.repos, category, package).ok()?;
        let visible = |c: &&portage_repo::Candidate| {
            portage_repo::is_visible(c, category, package, context.config)
        };
        let accepted = best_candidate(candidates.iter().filter(visible));
        let masked = accepted.is_none();
        let best = accepted
            .or_else(|| best_candidate(candidates.iter()))?
            .clone();
        let pf = format!("{package}-{}", best.version);
        let metadata =
            portage_repo::repo_aux_metadata(&best.repo_location, category, &pf).unwrap_or_default();
        Some(Self {
            category: category.to_string(),
            package: package.to_string(),
            best,
            masked,
            metadata,
        })
    }

    fn metadata(&self, key: &str) -> &str {
        self.metadata.get(key).map_or("", String::as_str)
    }

    fn print(&self, context: SearchContext<'_>, verbose: bool) {
        let color = context.color;
        let name = color.c("bold", &format!("{}/{}", self.category, self.package));
        let star = color.c("GOOD", "*");
        if self.masked {
            println!("{star}  {name} {}", color.c("BAD", "[ Masked ]"));
        } else {
            println!("{star}  {name}");
        }
        if !verbose {
            return;
        }
        let installed =
            portage_repo::installed_versions(context.root, &self.category, &self.package);
        let installed = match installed.as_slice() {
            [] => "[ Not Installed ]".to_string(),
            versions => versions.join(" "),
        };
        let line = |label: &str, gap: &str, value: &str| {
            println!("      {}{gap}{value}", color.c("darkgreen", label));
        };
        line("Latest version available:", " ", &self.best.version);
        line("Latest version installed:", " ", &installed);
        line("Homepage:", "      ", self.metadata("HOMEPAGE"));
        line("Description:", "   ", self.metadata("DESCRIPTION"));
        line("License:", "       ", self.metadata("LICENSE"));
        println!();
    }
}

/// The highest version; of two equal ones, that of the preferred repository.
fn best_candidate<'c>(
    candidates: impl Iterator<Item = &'c portage_repo::Candidate>,
) -> Option<&'c portage_repo::Candidate> {
    candidates.max_by(|a, b| {
        portage_versions::vercmp(&a.version, &b.version)
            .unwrap_or(0)
            .cmp(&0)
            .then_with(|| a.repo_priority.cmp(&b.repo_priority))
    })
}

/// The report for a short name several packages have: a search result with
/// exactly those packages.
// Portage: _emerge/depgraph.py, ambiguous_package_name
pub(crate) fn render_ambiguous_search_output(
    context: SearchContext<'_>,
    key: &str,
    cps: &[String],
) {
    print_results_header(key, context.color);
    for hit in cps.iter().filter_map(|cp| SearchHit::find(context, cp)) {
        hit.print(context, true);
    }
    print_results_footer(cps.len(), context.color);
    eprintln!("!!! The short ebuild name \"{key}\" is ambiguous. Please specify");
    eprintln!("!!! one of the above fully-qualified ebuild names instead.\n");
}
