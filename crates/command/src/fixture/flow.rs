pub const PARALLEL: &str = r#"
[[stage]]
name = "plan"
[[stage]]
name = "implement"
checkout = "worktree"
[[stage]]
name = "security"
after = "implement"
reviewers = ["vimes"]
brief = "Check the lock."
model = "brass"
effort = "high"
rounds = 2
on_revise = "implement"
[[stage]]
name = "review"
after = "implement"
reviewers = ["carrot"]
brief = "Check the lamp."
model = "copper"
effort = "low"
[[stage]]
name = "merge"
after = ["security", "review"]
merge = "squash"
"#;
