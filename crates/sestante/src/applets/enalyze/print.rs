//! Line wrapping for the long flag lists of `enalyze`.

/// Wraps `text` like Python's `textwrap.TextWrapper` as gentoolkit uses it:
/// words are kept whole unless longer than the line, a hyphen is no break
/// point, and white space at a break is dropped.
pub fn wrap(text: &str, width: usize, first: &str, rest: &str) -> String {
    let mut chunks: Vec<String> = Vec::new();
    for (i, word) in text.split_whitespace().enumerate() {
        if i > 0 {
            chunks.push(" ".to_string());
        }
        chunks.push(word.to_string());
    }
    chunks.reverse();
    let mut lines: Vec<String> = Vec::new();
    while !chunks.is_empty() {
        let indent = if lines.is_empty() { first } else { rest };
        let avail = width as isize - indent.chars().count() as isize;
        let mut cur: Vec<String> = Vec::new();
        let mut len = 0isize;
        if !lines.is_empty() && chunks.last().is_some_and(|c| c.trim().is_empty()) {
            chunks.pop();
        }
        while let Some(c) = chunks.last() {
            let l = c.chars().count() as isize;
            if len + l <= avail {
                len += l;
                cur.push(chunks.pop().unwrap_or_default());
            } else {
                break;
            }
        }
        if chunks
            .last()
            .is_some_and(|c| c.chars().count() as isize > avail)
        {
            let space = if avail < 1 { 1 } else { (avail - len) as usize };
            if let Some(c) = chunks.pop() {
                let (head, tail): (String, String) = (
                    c.chars().take(space).collect(),
                    c.chars().skip(space).collect(),
                );
                cur.push(head);
                if !tail.is_empty() {
                    chunks.push(tail);
                }
            }
        }
        if cur.last().is_some_and(|c| c.trim().is_empty()) {
            cur.pop();
        }
        if !cur.is_empty() {
            lines.push(format!("{indent}{}", cur.concat()));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_the_width_and_indents_continuation_lines() {
        let t = wrap("aaa, bbb, ccc, ddd", 12, "k ", "  ");
        assert_eq!(t, "k aaa, bbb,\n  ccc, ddd");
    }

    #[test]
    fn keeps_hyphenated_words_and_splits_long_ones() {
        assert_eq!(wrap("aa bc-def", 7, "", ""), "aa\nbc-def");
        assert_eq!(wrap("abcdefgh", 3, "", ""), "abc\ndef\ngh");
    }
}
