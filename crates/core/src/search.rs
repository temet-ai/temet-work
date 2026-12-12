//! Matching issues from a tracker's last successful listing.

use crate::ids::ProjectId;
use std::collections::HashSet;

/// An issue as listed by its tracker. A held close may retain text for a direct read.
pub struct ListedIssue<'a> {
    /// The project or area whose tracker listed it.
    pub project: &'a ProjectId,
    /// The tracker's key.
    pub key: &'a str,
    /// The title at the same sync as the body.
    pub title: &'a str,
    /// Text from that sync.
    pub body: &'a str,
    /// Whether the most recent successful sync still lists this issue as open.
    pub listed_last: bool,
}

/// The numbers that match every literal word in either field, in listing order.
pub fn matching_issues<'a>(
    project: &ProjectId,
    words: &str,
    issues: impl IntoIterator<Item = ListedIssue<'a>>,
) -> Result<Vec<u64>, String> {
    let terms: Vec<_> = words.split_whitespace().map(str::to_lowercase).collect();
    if terms.is_empty() {
        return Err("issue search needs at least one word".into());
    }
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for row in issues {
        if row.project != project || !row.listed_last {
            continue;
        }
        let Ok(number) = row.key.parse::<u64>() else {
            continue;
        };
        let title = row.title.to_lowercase();
        let mut body = None;
        if terms.iter().all(|word| {
            title.contains(word)
                || body
                    .get_or_insert_with(|| row.body.to_lowercase())
                    .contains(word)
        }) && seen.insert(number)
        {
            found.push(number);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_search_matches_open_titles_and_bodies_literally() {
        let watch = ProjectId::new("watch");
        let guild = ProjectId::new("guild");
        for (title, body, words, hit) in [
            ("Repair", "Lamp", "lamp", true),
            ("Lamp", "", "LAMP", true),
            (
                "Oil the Lamp",
                "On Treacle Mine Road",
                "  tREAcle\tLAMP\n",
                true,
            ),
            ("Lamp [12]", "Oil", "[12]", true),
            ("Lamp 12", "Oil", "[12]", false),
            ("Lamp", "Oil", "l.mp", false),
            ("Lamp", "Oil", "lamp smoke", false),
            ("Lamp", "Oil", "mpoi", false),
            ("Lämp", "", "LÄMP", true),
        ] {
            let rows = [
                (&watch, "12", true),
                (&watch, "12", true),
                (&watch, "13", false),
                (&guild, "14", true),
                (&watch, "watch", true),
            ]
            .map(|(project, key, listed_last)| ListedIssue {
                project,
                key,
                title,
                body,
                listed_last,
            });
            let found = matching_issues(&watch, words, rows).unwrap();
            assert_eq!(found, if hit { vec![12] } else { vec![] }, "{words:?}");
        }
        assert!(matching_issues(&watch, " \t ", []).is_err());
    }
}
