//! The commands that change the machine's projects, groups and agents: how their words
//! parse, who may send them, and what the world alone refuses.

use super::*;
use crate::command::Command;

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_string()).collect()
}

#[test]
fn the_words_of_each_command_become_its_change() {
    let ok = |kind: &str, verb: &str, id: &str, w: &[&str]| {
        MachineChange::parse(kind, verb, id, &words(w)).unwrap_or_else(|e| panic!("{e}"))
    };
    let cases = [
        (
            ok("project", "remove", "ankh", &[]),
            MachineChange::ProjectRemove { id: "ankh".into() },
        ),
        (
            ok(
                "project",
                "set",
                "ankh",
                &["authors=main", "path=/srv/ankh"],
            ),
            MachineChange::ProjectSet {
                id: "ankh".into(),
                authors: Some("main".into()),
                path: Some("/srv/ankh".into()),
            },
        ),
        (
            ok(
                "group",
                "add",
                "night",
                &["projects=ankh,clacks", "does=refine,author", "agent=clerk"],
            ),
            MachineChange::GroupAdd {
                id: "night".into(),
                name: None,
                projects: vec!["ankh".into(), "clacks".into()],
                milestones: Vec::new(),
                does: vec!["refine".into(), "author".into()],
                agent: "clerk".into(),
            },
        ),
        (
            ok("group", "set", "watch", &["projects=ankh", "milestones="]),
            MachineChange::GroupSet {
                id: "watch".into(),
                name: None,
                projects: Some(vec!["ankh".into()]),
                milestones: Some(Vec::new()),
                does: None,
                agent: None,
            },
        ),
        (
            ok("agent", "add", "deep", &["runtime=fake", "model=hex"]),
            MachineChange::AgentAdd {
                id: "deep".into(),
                runtime: "fake".into(),
                model: "hex".into(),
                effort: None,
            },
        ),
        (
            ok("agent", "set", "deep", &["effort="]),
            MachineChange::AgentSet {
                id: "deep".into(),
                runtime: None,
                model: None,
                effort: Some(String::new()),
            },
        ),
    ];
    for (parsed, expected) in cases {
        assert_eq!(parsed, expected);
        let wire = serde_json::to_string(&Command::Machine {
            change: expected.clone(),
        })
        .unwrap();
        let back: Command = serde_json::from_str(&wire).unwrap();
        assert_eq!(back, Command::Machine { change: expected }, "{wire}");
    }
    let refused = [
        (("group", "set", "watch", &[][..]), "needs one of"),
        (("group", "set", "watch", &["colour=red"][..]), "takes name"),
        (
            ("project", "set", "ankh", &["authors"][..]),
            "not key=value",
        ),
        (
            ("project", "set", "ankh", &["path=a", "path=b"][..]),
            "twice",
        ),
        (
            ("agent", "add", "deep", &["runtime=fake"][..]),
            "needs model",
        ),
        (
            ("group", "add", "night", &["does=refine"][..]),
            "needs projects",
        ),
        (("project", "remove", "ankh", &["path=a"][..]), "takes no"),
        (("project", "set", "", &["path=a"][..]), "needs an id"),
        (("area", "add", "x", &[][..]), "no area add"),
    ];
    for ((kind, verb, id, w), why) in refused {
        let got = MachineChange::parse(kind, verb, id, &words(w)).unwrap_err();
        assert!(got.contains(why), "{kind} {verb} {w:?}: {got}");
    }
}
