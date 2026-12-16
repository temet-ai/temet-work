//! Notes: what an agent, a person or an outside client learned on an issue,
//! kept on it for the agents that come after. `temet-work note` records one;
//! the same id again records nothing.

/// Whether `id` is a UUID in its usual text form: 32 hex digits in groups of
/// 8, 4, 4, 4 and 12, split by hyphens.
pub fn is_uuid(id: &str) -> bool {
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, n)| g.len() == n && g.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl crate::model::IssueStep {
    pub fn first_reads(&self) -> impl Iterator<Item = (&str, &crate::prompt::ResultRead)> {
        let mut seen = std::collections::BTreeSet::new();
        self.by_loop
            .iter()
            .flat_map(|l| &l.prompts)
            .filter(|p| p.delivered)
            .flat_map(|p| &p.parts)
            .flat_map(|p| p.results.iter().map(|r| (p.key.as_str(), r)))
            .filter(move |(_, r)| r.producer.is_none_or(|n| n < self.step) && seen.insert(&r.note))
    }
}
