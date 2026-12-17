//! An issue's title as `type(KEY): description`, such as `fix(812): the gate stays open`, in
//! a project whose stage file lists `issue_types`. KEY is the issue's own in its tracker.

use crate::flow::Facts;

/// How many characters a typed title's description may have.
pub const DESCRIPTION_CHARS: usize = 80;

/// The parts of a typed title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Typed<'a> {
    kind: &'a str,
    key: Option<&'a str>,
    description: &'a str,
}

impl Facts {
    /// The parts of `title`, when it starts with one of the project's types.
    fn typed<'a>(&self, title: &'a str) -> Option<Typed<'a>> {
        let (head, description) = title.trim().split_once(':')?;
        let (kind, key) = match head.split_once('(') {
            None => (head, None),
            Some((kind, key)) => (kind, Some(key.strip_suffix(')')?)),
        };
        let description = description.trim();
        (self.issue_types.iter().any(|t| t == kind) && !description.is_empty()).then_some(Typed {
            kind,
            key,
            description,
        })
    }

    /// Why a new issue may not have `title`, when the project lists types: it has none of
    /// them, names a key before it has one, or describes the problem at length.
    pub fn check_title(&self, title: &str) -> Result<(), String> {
        let Some(first) = self.issue_types.first() else {
            return Ok(());
        };
        let Some(typed) = self.typed(title) else {
            return Err(format!(
                "the title {title:?} needs a type: write \"{first}: what is wrong, in a few \
                 words\", with one of {}",
                self.issue_types.join(", ")
            ));
        };
        if typed.key.is_some() {
            return Err(format!(
                "write the title as \"{}: {}\": the issue's own number goes in once it is filed",
                typed.kind, typed.description
            ));
        }
        let length = typed.description.chars().count();
        if length > DESCRIPTION_CHARS {
            return Err(format!(
                "the title's description has {length} characters, over {DESCRIPTION_CHARS}: \
                 shorten it, and put the rest in the body"
            ));
        }
        Ok(())
    }

    /// `title` with `key` in it, when it is typed and names no key yet.
    pub fn keyed_title(&self, title: &str, key: &str) -> Option<String> {
        self.typed(title)
            .filter(|t| t.key.is_none())
            .map(|t| format!("{}({key}): {}", t.kind, t.description))
    }

    /// What `title` says after its type and key; the whole title when it has no type.
    pub fn title_description<'a>(&self, title: &'a str) -> &'a str {
        self.typed(title)
            .map_or_else(|| title.trim(), |t| t.description)
    }

    /// `description` as the title of an issue of type `kind`, in a project that lists it.
    pub fn title_of(&self, kind: &str, description: String) -> String {
        if self.issue_types.iter().any(|t| t == kind) {
            format!("{kind}: {description}")
        } else {
            description
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DESCRIPTION_CHARS, Facts};

    #[test]
    fn a_title_names_its_type_then_its_own_key_and_a_short_description() {
        let facts = Facts {
            issue_types: vec!["fix".into(), "feat".into()],
            ..Facts::default()
        };
        let long = format!("fix: {}", "x".repeat(DESCRIPTION_CHARS + 1));
        for (title, refused, keyed, description) in [
            (
                "fix: the gate stays open",
                None,
                Some("fix(812): the gate stays open"),
                "the gate stays open",
            ),
            (
                " feat:ring at dusk: twice ",
                None,
                Some("feat(812): ring at dusk: twice"),
                "ring at dusk: twice",
            ),
            (
                "fix(7): the gate stays open",
                Some("the issue's own number goes in once it is filed"),
                None,
                "the gate stays open",
            ),
            (
                "Wind the clock",
                Some("one of fix, feat"),
                None,
                "Wind the clock",
            ),
            ("Fix: the gate", Some("needs a type"), None, "Fix: the gate"),
            ("lamp: is out", Some("needs a type"), None, "lamp: is out"),
            ("fix:", Some("needs a type"), None, "fix:"),
            ("fix(7: gate", Some("needs a type"), None, "fix(7: gate"),
            (&long, Some("has 81 characters, over 80"), None, &long[5..]),
        ] {
            let checked = facts.check_title(title);
            match refused {
                None => assert_eq!(checked, Ok(()), "{title}"),
                Some(why) => assert!(checked.unwrap_err().contains(why), "{title}"),
            }
            if title != long {
                assert_eq!(facts.keyed_title(title, "812").as_deref(), keyed, "{title}");
            }
            assert_eq!(facts.title_description(title), description, "{title}");
        }
        assert_eq!(
            facts.title_of("fix", "Main is red".into()),
            "fix: Main is red"
        );

        let none = Facts::default();
        assert_eq!(none.check_title("Wind the clock"), Ok(()));
        assert_eq!(none.keyed_title("fix: the gate", "812"), None);
        assert_eq!(none.title_description("fix: the gate"), "fix: the gate");
        assert_eq!(none.title_of("fix", "Main is red".into()), "Main is red");
    }
}
