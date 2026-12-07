//! The issues a pull request's description closes, read from its closing
//! words: one reading for the code host part, which links a commit that landed
//! to the issues its pull request closes ([`crate::Event::Landed`]), and for the
//! mirror, which links a pull request to its issue.

/// The words that close an issue, as the code hosts temet-work serves read
/// them by default.
const WORDS: [&str; 9] = [
    "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved",
];

/// The issue numbers `text` closes, in the order it names them, each once: a
/// closing word in any case, at the start of a word, then one space, `#` and
/// digits. A reference to another repository (`other/repo#3`) and a number
/// with no closing word before it close nothing.
pub fn closes_in(text: &str) -> Vec<u64> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let starts_word = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
        let word_end = bytes[at..]
            .iter()
            .position(|b| !b.is_ascii_alphabetic())
            .map_or(bytes.len(), |n| at + n);
        if !starts_word || word_end == at {
            at += 1;
            continue;
        }
        let word = text[at..word_end].to_ascii_lowercase();
        if WORDS.contains(&word.as_str())
            && let Some(rest) = text[word_end..].strip_prefix(" #")
        {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let after = rest[digits.len()..].chars().next();
            if !digits.is_empty()
                && !after.is_some_and(|c| c.is_alphanumeric())
                && let Ok(n) = digits.parse::<u64>()
                && !found.contains(&n)
            {
                found.push(n);
            }
        }
        at = word_end;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::closes_in;

    #[test]
    fn closing_words_name_issues_in_order_once() {
        assert_eq!(
            closes_in("Fixes #7, closes #9, resolves other/repo#3, prefixes #4, see #5, fixes #7"),
            vec![7, 9]
        );
        assert_eq!(closes_in("CLOSED #12."), vec![12]);
        assert_eq!(closes_in("Closes #12a"), Vec::<u64>::new());
        assert_eq!(closes_in("closes#12"), Vec::<u64>::new());
        assert_eq!(closes_in(""), Vec::<u64>::new());
    }
}
