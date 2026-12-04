//! Terminal line encoding: UTF-8 text plus style runs.
//!
//! A line is the text without its terminator and a list of
//! `(start, len, fg, bg, attrs)` runs (§4.3 of ponte's architecture). The
//! offsets count Unicode scalar values (Rust's `char`), so a slice does not
//! depend on the UTF-8 byte width.

use serde::{Deserialize, Serialize};

/// One line of terminal output.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// The line's text, without a trailing newline.
    pub text: String,
    /// Style runs over `text`, in increasing `start` order and not
    /// overlapping. A line with no style carries an empty list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<StyleRun>,
}

impl Line {
    /// A line with no styling.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            styles: Vec::new(),
        }
    }
}

impl From<&str> for Line {
    fn from(text: &str) -> Self {
        Self::plain(text)
    }
}

impl From<String> for Line {
    fn from(text: String) -> Self {
        Self::plain(text)
    }
}

/// A styled range of a line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleRun {
    /// First character of the run, counting Unicode scalar values from 0.
    pub start: u32,
    /// How many characters the run covers.
    pub len: u32,
    /// Foreground colour; `None` means the terminal default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg: Option<Color>,
    /// Background colour; `None` means the terminal default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<Color>,
    /// Text attributes such as bold or underline.
    #[serde(default, skip_serializing_if = "Attrs::is_empty")]
    pub attrs: Attrs,
}

/// A colour the terminal can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Color {
    /// A slot of the 256-colour palette; 0-15 are the ANSI colours.
    Indexed(u8),
    /// A direct RGB colour.
    Rgb {
        /// Red channel.
        r: u8,
        /// Green channel.
        g: u8,
        /// Blue channel.
        b: u8,
    },
}

/// Text attributes of a style run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Attrs {
    /// Bold or increased intensity.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    /// Faint or decreased intensity.
    #[serde(default, skip_serializing_if = "is_false")]
    pub dim: bool,
    /// Italic.
    #[serde(default, skip_serializing_if = "is_false")]
    pub italic: bool,
    /// Underlined.
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
    /// Slow blink.
    #[serde(default, skip_serializing_if = "is_false")]
    pub blink: bool,
    /// Foreground and background swapped.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reverse: bool,
    /// Concealed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// Struck through.
    #[serde(default, skip_serializing_if = "is_false")]
    pub strikethrough: bool,
}

impl Attrs {
    /// Whether this value sets no attribute at all.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}
