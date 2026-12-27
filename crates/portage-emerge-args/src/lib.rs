//! The `emerge` option table and a parser that turns argv into tokens.
//!
//! The table records every long option Portage 3.0.83 recognizes, its short
//! letter, the shape of its value, and whether portuale implements it. The
//! parser decides only that shape: which words are values and which are
//! positionals, and which word each value came from. What a value means is the
//! caller's business.
//!
//! A long name matching exactly one table row, or a unique prefix of one long
//! name, names that row.
//!
//! A short word longer than two bytes is a bundle, applied left to right. `X`
//! takes the rest of the bundle or the next word; `j`, `l` and `D` do so only
//! as the bundle's first letter, and a non-numeric rest is read as more flags.
//! An optional-value letter at the end of a bundle takes the next word when
//! `separate` accepts it when every letter of the bundle is an optional-value
//! option. An unknown letter is reported as the whole word when it comes first
//! and as the single letter otherwise.
//!
//! A row with `implemented: false` is recognized but not accepted: [`parse`]
//! reports it as [`ParseError::Unknown`]. The caller's reporter uses
//! [`lookup_reported`] to tell an unknown word from a Portage option the
//! parser did not claim, which includes some options portuale implements.
//!
//! Optional-value options record the separate-word set in `separate`; an
//! `=value` outside an enforced [`Accept::Choices`] set is an
//! [`ParseError::InvalidChoice`]. Other inline spellings are returned as the
//! value so the caller can report them the way it already does.

mod reported;
mod table;

pub use reported::{ACTIONS, BOOLEAN_OPTIONS, Category, Lookup, VALUE_OPTIONS, lookup_reported};
pub use table::OPTIONS;

/// The values an option's word may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    /// One of these exact spellings.
    Choices(&'static [&'static str]),
    /// A non-negative integer.
    Integer,
    /// A non-negative integer or one of these exact spellings.
    IntegerOr(&'static [&'static str]),
    /// A non-negative float.
    Float,
    /// Any text; the caller interprets it.
    Any,
}

/// What an option does with the word after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Takes no value.
    Flag,
    /// Always takes the next word or an `=value`.
    Value,
    /// May be bare, take `=value`, or take the next word when it matches
    /// `separate`.
    OptionalValue {
        /// Which next words are consumed as the value.
        separate: Accept,
        /// Which `=value` spellings the tokeniser accepts.
        inline: Accept,
    },
    /// A flag that selects the command.
    Action,
}

/// One row of [`OPTIONS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptSpec {
    /// The long name, with its leading `--`.
    pub long: &'static str,
    /// The short letter, if the option has one.
    pub short: Option<char>,
    /// What the option does with a value.
    pub kind: Kind,
    /// Whether portuale accepts the option today.
    pub implemented: bool,
}

/// One token of an `emerge` command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token<'a> {
    /// An option, with its value and the argv positions involved.
    Opt {
        /// The table row the word matched.
        spec: &'static OptSpec,
        /// The value, if the option takes one.
        value: Option<&'a str>,
        /// The argv position of the option word.
        index: usize,
        /// The argv position of a separate value word.
        value_index: Option<usize>,
    },
    /// A word that is not an option.
    Positional {
        /// The word itself.
        text: &'a str,
        /// Its argv position.
        index: usize,
    },
}

/// Why [`parse`] rejected an argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// A word that is not an option the table accepts.
    Unknown {
        /// The argv position of the word.
        index: usize,
        /// The text the caller's reporter prints for it.
        shown: String,
    },
    /// A value-taking option at the end of argv.
    MissingValue {
        /// The argv position of the option.
        index: usize,
        /// The long name, with its leading `--`.
        long: &'static str,
    },
    /// An `=value` outside the option's enforced choice set.
    InvalidChoice {
        /// The argv position of the option.
        index: usize,
        /// The long name, with its leading `--`.
        long: &'static str,
        /// The rejected value.
        value: String,
    },
}

/// The table row for `name`, with or without its leading `--`.
pub fn lookup_long(name: &str) -> Option<&'static OptSpec> {
    let name = name.strip_prefix("--").unwrap_or(name);
    OPTIONS
        .iter()
        .find(|spec| spec.long.strip_prefix("--") == Some(name))
}

/// The row for an exact `name` or for the one row whose name starts with it.
fn resolve_long(name: &str) -> Option<&'static OptSpec> {
    let name = name.strip_prefix("--").unwrap_or(name);
    if let Some(spec) = OPTIONS
        .iter()
        .find(|spec| spec.long.strip_prefix("--") == Some(name))
    {
        return Some(spec);
    }
    let mut matches = OPTIONS.iter().filter(|spec| {
        spec.long
            .strip_prefix("--")
            .is_some_and(|long| long.starts_with(name))
    });
    let first = matches.next()?;
    (matches.next().is_none()).then_some(first)
}

/// The table row whose short letter is `letter`.
pub fn lookup_short(letter: char) -> Option<&'static OptSpec> {
    OPTIONS.iter().find(|spec| spec.short == Some(letter))
}

/// Splits `argv` into options and positionals.
///
/// # Errors
///
/// Returns [`ParseError::Unknown`] for a word the table does not accept,
/// [`ParseError::MissingValue`] when a value-taking option ends argv, and
/// [`ParseError::InvalidChoice`] when an inline value is outside its option's
/// enforced choices.
pub fn parse(argv: &[String]) -> Result<Vec<Token<'_>>, ParseError> {
    parse_with(argv, false)
}

/// Splits `argv` into options and positionals, accepting every table row.
///
/// Unlike [`parse`], a row with `implemented: false` is a normal option here.
/// A caller that runs the real `emerge` uses this to tell an option Portage
/// knows from one it does not.
///
/// # Errors
///
/// Returns the same errors as [`parse`], including
/// [`ParseError::Unknown`] for a word the table does not accept at all and
/// for an illegal shape such as a flag with an inline value.
pub fn parse_recognized(argv: &[String]) -> Result<Vec<Token<'_>>, ParseError> {
    parse_with(argv, true)
}

/// [`parse`] with the choice of accepting unimplemented rows.
fn parse_with(argv: &[String], recognized: bool) -> Result<Vec<Token<'_>>, ParseError> {
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < argv.len() {
        let word = argv[index].as_str();
        if !word.starts_with('-') {
            tokens.push(Token::Positional { text: word, index });
            index += 1;
        } else if word == "-" || word == "--" {
            return Err(unknown(index, word));
        } else if let Some(rest) = word.strip_prefix("--") {
            index = parse_long(argv, index, rest, &mut tokens, recognized)?;
        } else {
            index = parse_short(argv, index, &word[1..], &mut tokens, recognized)?;
        }
    }
    Ok(tokens)
}

/// Whether `word` is accepted where `accept` applies.
fn accepts(accept: Accept, word: &str) -> bool {
    match accept {
        Accept::Choices(choices) => choices.contains(&word),
        Accept::Integer => word.parse::<u64>().is_ok(),
        Accept::IntegerOr(choices) => word.parse::<u64>().is_ok() || choices.contains(&word),
        Accept::Float => word.parse::<f64>().is_ok_and(|value| value >= 0.0),
        Accept::Any => true,
    }
}

/// An unknown word, reported exactly as it appears in argv.
fn unknown(index: usize, shown: &str) -> ParseError {
    ParseError::Unknown {
        index,
        shown: shown.to_string(),
    }
}

/// One `--name` or `--name=value` word; returns the next argv position.
fn parse_long<'a>(
    argv: &'a [String],
    index: usize,
    rest: &'a str,
    tokens: &mut Vec<Token<'a>>,
    recognized: bool,
) -> Result<usize, ParseError> {
    let (name, inline) = match rest.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (rest, None),
    };
    let Some(spec) = resolve_long(name).filter(|spec| recognized || spec.implemented) else {
        return Err(unknown(index, argv[index].as_str()));
    };
    let (value, value_index, next) = match spec.kind {
        Kind::Flag | Kind::Action => {
            if inline.is_some() {
                return Err(unknown(index, argv[index].as_str()));
            }
            (None, None, index + 1)
        }
        Kind::Value => match inline {
            Some(value) => (Some(value), None, index + 1),
            None => match argv.get(index + 1) {
                Some(value) => (Some(value.as_str()), Some(index + 1), index + 2),
                None => {
                    return Err(ParseError::MissingValue {
                        index,
                        long: spec.long,
                    });
                }
            },
        },
        Kind::OptionalValue {
            separate,
            inline: inline_accept,
        } => match inline {
            Some(value) => {
                if let Accept::Choices(choices) = inline_accept
                    && !choices.contains(&value)
                {
                    return Err(ParseError::InvalidChoice {
                        index,
                        long: spec.long,
                        value: value.to_string(),
                    });
                }
                (Some(value), None, index + 1)
            }
            None => match argv.get(index + 1) {
                Some(value) if accepts(separate, value) => {
                    (Some(value.as_str()), Some(index + 1), index + 2)
                }
                _ => (None, None, index + 1),
            },
        },
    };
    tokens.push(Token::Opt {
        spec,
        value,
        index,
        value_index,
    });
    Ok(next)
}

/// One short word, either a single letter or a bundle; returns the next argv
/// position.
fn parse_short<'a>(
    argv: &'a [String],
    index: usize,
    letters: &'a str,
    tokens: &mut Vec<Token<'a>>,
    recognized: bool,
) -> Result<usize, ParseError> {
    if letters.len() == 1 {
        return parse_single_short(
            argv,
            index,
            letters.chars().next().unwrap(),
            tokens,
            recognized,
        );
    }
    parse_bundle(argv, index, letters, tokens, recognized)
}

/// A two-byte short word, whose option may take a separate value.
fn parse_single_short<'a>(
    argv: &'a [String],
    index: usize,
    letter: char,
    tokens: &mut Vec<Token<'a>>,
    recognized: bool,
) -> Result<usize, ParseError> {
    let Some(spec) = lookup_short(letter).filter(|spec| recognized || spec.implemented) else {
        return Err(unknown(index, &format!("-{letter}")));
    };
    // The version short is accepted only inside a bundle, as today.
    if letter == 'V' {
        return Err(unknown(index, &format!("-{letter}")));
    }
    let (value, value_index, next) = match spec.kind {
        Kind::Flag | Kind::Action => (None, None, index + 1),
        Kind::Value => match argv.get(index + 1) {
            Some(value) => (Some(value.as_str()), Some(index + 1), index + 2),
            None => {
                return Err(ParseError::MissingValue {
                    index,
                    long: spec.long,
                });
            }
        },
        Kind::OptionalValue { separate, .. } => match argv.get(index + 1) {
            Some(value) if accepts(separate, value) => {
                (Some(value.as_str()), Some(index + 1), index + 2)
            }
            _ => (None, None, index + 1),
        },
    };
    tokens.push(Token::Opt {
        spec,
        value,
        index,
        value_index,
    });
    Ok(next)
}

/// A short bundle, applied left to right; returns the next argv position.
fn parse_bundle<'a>(
    argv: &'a [String],
    index: usize,
    letters: &'a str,
    tokens: &mut Vec<Token<'a>>,
    recognized: bool,
) -> Result<usize, ParseError> {
    let mut segment = letters;
    let mut initial = true;
    'segment: loop {
        let optional_only = segment.chars().all(|letter| {
            lookup_short(letter).is_some_and(|spec| matches!(spec.kind, Kind::OptionalValue { .. }))
        });
        for (position, (offset, letter)) in segment.char_indices().enumerate() {
            if initial && position == 0 && matches!(letter, 'j' | 'l' | 'D') {
                let spec = short_spec(letter);
                let rest = &segment[offset + 1..];
                let Kind::OptionalValue { separate, .. } = spec.kind else {
                    unreachable!("these shorts are optional-value options");
                };
                if accepts(separate, rest) {
                    tokens.push(Token::Opt {
                        spec,
                        value: Some(rest),
                        index,
                        value_index: None,
                    });
                    return Ok(index + 1);
                }
                tokens.push(Token::Opt {
                    spec,
                    value: None,
                    index,
                    value_index: None,
                });
                segment = rest;
                initial = false;
                continue 'segment;
            }
            if letter == 'j' || letter == 'l' {
                return Err(unknown_letter(index, segment, position, letter));
            }
            let Some(spec) = lookup_short(letter).filter(|spec| recognized || spec.implemented)
            else {
                return Err(unknown_letter(index, segment, position, letter));
            };
            match spec.kind {
                Kind::Flag | Kind::Action => {
                    tokens.push(Token::Opt {
                        spec,
                        value: None,
                        index,
                        value_index: None,
                    });
                }
                Kind::OptionalValue { .. } => {
                    let trailing = optional_only && offset + letter.len_utf8() == segment.len();
                    if let Some(next) = bundle_optional_value(argv, index, spec, trailing, tokens) {
                        return Ok(next);
                    }
                }
                Kind::Value => {
                    let rest = &segment[offset + 1..];
                    let (value, value_index, next) = if rest.is_empty() {
                        match argv.get(index + 1) {
                            Some(value) => (Some(value.as_str()), Some(index + 1), index + 2),
                            None => {
                                return Err(ParseError::MissingValue {
                                    index,
                                    long: spec.long,
                                });
                            }
                        }
                    } else {
                        (Some(rest), None, index + 1)
                    };
                    tokens.push(Token::Opt {
                        spec,
                        value,
                        index,
                        value_index,
                    });
                    return Ok(next);
                }
            }
        }
        return Ok(index + 1);
    }
}

/// Applies one optional-value letter in a bundle; returns the next argv
/// position when the trailing letter consumed the next word.
fn bundle_optional_value<'a>(
    argv: &'a [String],
    index: usize,
    spec: &'static OptSpec,
    trailing: bool,
    tokens: &mut Vec<Token<'a>>,
) -> Option<usize> {
    let Kind::OptionalValue { separate, .. } = spec.kind else {
        unreachable!("called for an optional-value option");
    };
    if trailing
        && let Some(value) = argv.get(index + 1)
        && accepts(separate, value)
    {
        tokens.push(Token::Opt {
            spec,
            value: Some(value.as_str()),
            index,
            value_index: Some(index + 1),
        });
        return Some(index + 2);
    }
    tokens.push(Token::Opt {
        spec,
        value: None,
        index,
        value_index: None,
    });
    None
}

/// The row for a short letter the bundle loop handles itself.
fn short_spec(letter: char) -> &'static OptSpec {
    lookup_short(letter).expect("the table defines every short handled here")
}

/// An unknown letter: the whole segment when first, else the letter alone.
fn unknown_letter(index: usize, segment: &str, position: usize, letter: char) -> ParseError {
    if position == 0 {
        unknown(index, &format!("-{segment}"))
    } else {
        unknown(index, &format!("-{letter}"))
    }
}

#[cfg(test)]
mod tests;
