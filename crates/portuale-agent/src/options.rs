//! Options the agent adds to a job's argument vector.
//!
//! Every `emerge` job gets `--ignore-default-opts`, so `EMERGE_DEFAULT_OPTS`
//! (where `--ask` usually lives) cannot stop a job at a prompt no v0 client can
//! answer. The option comes from the agent only: a token the client already
//! passed is left alone rather than duplicated, and any other applet gets
//! nothing.

use std::path::Path;

/// The option that keeps the user's `EMERGE_DEFAULT_OPTS` out of an emerge run.
pub const IGNORE_DEFAULT_OPTS: &str = "--ignore-default-opts";

/// Add the agent's options to `argv` and return the ones added.
///
/// An emerge job is either `emerge …` (the program's file name is `emerge`) or
/// `portuale emerge …`; the option goes right after the applet token. Indices
/// in `user_extra` are moved along when the insertion shifts them.
pub fn add_default_options(
    argv: &mut Vec<String>,
    user_extra: &mut Option<Vec<usize>>,
) -> Vec<String> {
    let Some(at) = emerge_insert_at(argv) else {
        return Vec::new();
    };
    if argv.iter().any(|argument| argument == IGNORE_DEFAULT_OPTS) {
        return Vec::new();
    }
    argv.insert(at, IGNORE_DEFAULT_OPTS.to_owned());
    if let Some(indices) = user_extra {
        for index in indices.iter_mut() {
            if *index >= at {
                *index += 1;
            }
        }
    }
    vec![IGNORE_DEFAULT_OPTS.to_owned()]
}

/// Where an agent option belongs, when `argv` names an emerge job.
fn emerge_insert_at(argv: &[String]) -> Option<usize> {
    let program = argv.first()?;
    let name = Path::new(program).file_name()?.to_str()?;
    if name == "emerge" {
        return Some(1);
    }
    if name == "portuale" && argv.get(1).map(String::as_str) == Some("emerge") {
        return Some(2);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(tokens: &[&str]) -> Vec<String> {
        tokens.iter().map(|token| (*token).to_owned()).collect()
    }

    #[test]
    fn emerge_gains_the_option_after_the_applet() {
        let mut tokens = argv(&["/usr/bin/emerge", "-pv", "sys-apps/portage"]);
        let added = add_default_options(&mut tokens, &mut None);
        assert_eq!(added, [IGNORE_DEFAULT_OPTS]);
        assert_eq!(
            tokens,
            argv(&[
                "/usr/bin/emerge",
                "--ignore-default-opts",
                "-pv",
                "sys-apps/portage"
            ])
        );
    }

    #[test]
    fn portuale_emerge_gains_the_option_after_its_applet() {
        let mut tokens = argv(&["/usr/bin/portuale", "emerge", "-a"]);
        let added = add_default_options(&mut tokens, &mut None);
        assert_eq!(added, [IGNORE_DEFAULT_OPTS]);
        assert_eq!(
            tokens,
            argv(&["/usr/bin/portuale", "emerge", "--ignore-default-opts", "-a"])
        );
    }

    #[test]
    fn an_emerge_named_program_with_a_path_gains_the_option() {
        let mut tokens = argv(&["./emerge", "sys-apps/portage"]);
        let added = add_default_options(&mut tokens, &mut None);
        assert_eq!(added, [IGNORE_DEFAULT_OPTS]);
        assert_eq!(tokens[1], IGNORE_DEFAULT_OPTS);
    }

    #[test]
    fn a_sestante_applet_gains_nothing() {
        let mut tokens = argv(&["/usr/bin/sestante", "list"]);
        let added = add_default_options(&mut tokens, &mut None);
        assert!(added.is_empty());
        assert_eq!(tokens, argv(&["/usr/bin/sestante", "list"]));
    }

    #[test]
    fn portuale_with_another_applet_gains_nothing() {
        let mut tokens = argv(&["/usr/bin/portuale", "pretend", "emerge", "foo"]);
        let added = add_default_options(&mut tokens, &mut None);
        assert!(added.is_empty());
        assert_eq!(
            tokens,
            argv(&["/usr/bin/portuale", "pretend", "emerge", "foo"])
        );
    }

    #[test]
    fn a_duplicated_option_is_left_alone() {
        let mut tokens = argv(&["/usr/bin/emerge", "--ignore-default-opts", "-p"]);
        let added = add_default_options(&mut tokens, &mut None);
        assert!(added.is_empty());
        assert_eq!(
            tokens,
            argv(&["/usr/bin/emerge", "--ignore-default-opts", "-p"])
        );
    }

    #[test]
    fn user_extra_indices_move_with_the_insertion() {
        let mut tokens = argv(&["/usr/bin/emerge", "-p", "sys-apps/portage"]);
        let mut user_extra = Some(vec![1, 2]);
        let added = add_default_options(&mut tokens, &mut user_extra);
        assert_eq!(added, [IGNORE_DEFAULT_OPTS]);
        assert_eq!(user_extra, Some(vec![2, 3]));
    }

    #[test]
    fn an_empty_argv_gains_nothing() {
        let mut tokens = Vec::new();
        let added = add_default_options(&mut tokens, &mut None);
        assert!(added.is_empty());
    }
}
