//! Values and helpers for tests, here and in the crates above.

use std::sync::LazyLock;

pub static EXAMPLES: LazyLock<std::collections::BTreeMap<&str, &str>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../tests/fixtures/redact.json")).unwrap());

pub mod cases {
    use crate::ids::ProjectId;
    use crate::tests_changed::BugRun;
    use crate::tests_changed::RunOutcome;
    use crate::tests_changed::TestRun;

    pub fn ankh() -> ProjectId {
        ProjectId::new("ankh")
    }

    /// The keys of ankh whose case is in the holdout, from the fixed hash.
    pub const HOLDOUT: [&str; 7] = ["6", "8", "11", "14", "23", "29", "37"];

    /// The keys of ankh whose case is in the working set.
    pub const WORKING: [&str; 7] = ["1", "2", "3", "4", "5", "7", "9"];

    pub fn run(base: RunOutcome, head: RunOutcome) -> BugRun {
        BugRun {
            command: "sh tests/check.sh".into(),
            base: "b".into(),
            head: "h".into(),
            at_base: TestRun {
                outcome: base,
                tail: "the base said so".into(),
            },
            at_head: TestRun {
                outcome: head,
                tail: "the head said so".into(),
            },
        }
    }
}

pub mod corpus {
    use crate::corpus::CorpusFile;
    use crate::corpus::hash_of;

    pub fn file(path: &str, text: &str) -> CorpusFile {
        CorpusFile {
            path: path.into(),
            sha256: hash_of(text.as_bytes()),
            size: text.len() as u64,
            kept: true,
        }
    }
}

pub mod files {

    pub const ROTA: &str = r#"
[project]
tracker = "clacks"

[checks]
ci = false

[checkout]
setup = "uv sync"

[merge]
how = "rebase"
by = "person"

[mirror]
image_branch = "assets/images"

[briefs]
reviewer = ".temet-work/briefs/reviewer.md"

[[milestone]]
name = "Next"

[milestone.merge]
by = "daemon"
"#;
}

pub mod tell {
    use crate::ids::AgentId;
    use crate::ids::IssueId;

    pub fn watch_12() -> IssueId {
        IssueId::new("watch", "12")
    }

    pub fn agent(id: &str) -> AgentId {
        AgentId::new(id)
    }
}
