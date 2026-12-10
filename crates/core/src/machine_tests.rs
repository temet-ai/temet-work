//! The commands that change the machine's projects, groups and agents: how their words
//! parse, who may send them, and what the world alone refuses.

use super::*;
use crate::command::{Command, Request};
use crate::event::Event;
use crate::ids::{GroupId, MilestoneId};
use crate::model::{AgentSpec, Role};
use std::collections::BTreeMap;

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_string()).collect()
}

fn spec(id: &str) -> AgentSpec {
    AgentSpec {
        id: id.into(),
        runtime: "fake".into(),
        model: "hex".into(),
        effort: None,
        escalate_to: None,
    }
}

fn listed(id: &str, escalate_to: Option<&str>) -> ListedAgent {
    ListedAgent {
        id: id.into(),
        runtime: "fake".into(),
        model: "hex".into(),
        effort: None,
        escalate_to: escalate_to.map(str::to_string),
    }
}

/// Two projects, `ankh` and `clacks`, a group `watch` taking both and running `clerk`, and
/// the agents `clerk` and `deep`, which escalates to `clerk`... and `spare`, named by none.
fn machine() -> World {
    let mut world = World::default();
    for (id, name) in [("ankh", "city/ankh"), ("clacks", "city/clacks")] {
        world.apply(&Event::ProjectAdded {
            project: ProjectId::new(id),
            tracker: "fake".into(),
            name: name.into(),
            code_host: None,
            repo: None,
        });
    }
    world.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh"), ProjectId::new("clacks")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("Clocks")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: Some(vec![Step::Refine, Step::Author]),
        agents: BTreeMap::from([
            (Role::Refiner, spec("clerk")),
            (Role::Author, spec("clerk")),
        ]),
    });
    world.listed_agents = vec![
        listed("clerk", None),
        listed("deep", Some("clerk")),
        listed("spare", None),
    ];
    world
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

#[test]
fn only_a_person_sends_them_and_the_world_refuses_what_it_cannot_do() {
    let world = machine();
    let change = |c: MachineChange| Command::Machine { change: c };
    let remove_project = |id: &str| MachineChange::ProjectRemove { id: id.into() };
    assert_eq!(
        world.events(None, &change(remove_project("clacks"))),
        Ok(Vec::new())
    );
    let agent = crate::ids::AgentId::new("watch-author-1");
    let why = world
        .events(Some(&agent), &change(remove_project("clacks")))
        .unwrap_err();
    assert!(
        why.contains("project remove is a person's") && why.contains("is an agent"),
        "{why}"
    );
    let set_group =
        |projects: &[&str], agent: Option<&str>, does: &[&str]| MachineChange::GroupSet {
            id: "watch".into(),
            name: None,
            projects: Some(projects.iter().map(|p| (*p).to_string()).collect()),
            milestones: None,
            does: (!does.is_empty()).then(|| does.iter().map(|d| (*d).to_string()).collect()),
            agent: agent.map(str::to_string),
        };
    let add_group = |id: &str, projects: &[&str]| MachineChange::GroupAdd {
        id: id.into(),
        name: None,
        projects: projects.iter().map(|p| (*p).to_string()).collect(),
        milestones: Vec::new(),
        does: vec!["refine".into()],
        agent: "clerk".into(),
    };
    let refused = [
        (remove_project("nobody"), "there is no project nobody"),
        (
            MachineChange::ProjectSet {
                id: "ankh".into(),
                authors: Some("0".into()),
                path: None,
            },
            "authors is a count of at least 1",
        ),
        (
            MachineChange::ProjectSet {
                id: "nobody".into(),
                authors: None,
                path: Some("/x".into()),
            },
            "there is no project nobody",
        ),
        (
            add_group("watch", &["ankh"]),
            "there is already a group watch",
        ),
        (add_group("night shift", &["ankh"]), "not a plain name"),
        (add_group("night", &["ghost"]), "there is no project ghost"),
        (
            MachineChange::GroupRemove {
                id: "nobody".into(),
            },
            "there is no group nobody",
        ),
        (
            set_group(&["ankh"], Some("ghost"), &[]),
            "there is no agent ghost",
        ),
        (set_group(&["ankh"], None, &["dance"]), "does:"),
        (
            set_group(&["ghost"], None, &[]),
            "there is no project ghost",
        ),
        (
            MachineChange::AgentAdd {
                id: "clerk".into(),
                runtime: "fake".into(),
                model: "hex".into(),
                effort: None,
            },
            "there is already a agent clerk",
        ),
        (
            MachineChange::AgentRemove { id: "clerk".into() },
            "still named by group watch, agent deep",
        ),
        (
            MachineChange::AgentRemove { id: "ghost".into() },
            "there is no agent ghost",
        ),
        (
            MachineChange::AgentSet {
                id: "ghost".into(),
                runtime: None,
                model: Some("x".into()),
                effort: None,
            },
            "there is no agent ghost",
        ),
    ];
    for (c, why) in refused {
        let got = world.events(None, &change(c.clone())).unwrap_err();
        assert!(got.contains(why), "{c:?}: {got}");
    }
    for ok in [
        add_group("night", &["ankh"]),
        set_group(&["ankh"], Some("deep"), &["refine"]),
        MachineChange::AgentRemove { id: "spare".into() },
        MachineChange::GroupRemove { id: "watch".into() },
    ] {
        assert_eq!(
            world.events(None, &change(ok.clone())),
            Ok(Vec::new()),
            "{ok:?}"
        );
    }
    let request = Request::new(None, change(remove_project("ankh")));
    assert!(request.command.changes() && !request.command.person_only());
}

#[test]
fn the_view_lists_the_projects_with_their_groups_and_the_agents_with_their_users() {
    let view = MachineView::of(&machine());
    let ids = |v: &[MachineProject]| v.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&view.projects), ["ankh", "clacks"]);
    assert_eq!(view.projects[0].groups, ["watch"]);
    assert_eq!(view.groups[0].agent, "clerk");
    assert_eq!(view.groups[0].does, ["refine", "author"]);
    let used: Vec<(&str, Vec<String>)> = view
        .agents
        .iter()
        .map(|a| (a.id.as_str(), a.used_by.clone()))
        .collect();
    assert_eq!(
        used,
        [
            ("clerk", vec!["watch".to_string()]),
            ("deep", vec![]),
            ("spare", vec![])
        ]
    );
}
