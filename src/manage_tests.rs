//! The machine file edited by a command keeps its comments and order, and the file the
//! daemon writes from what it holds reads back to the same projects, groups and agents.

use super::*;
use temet_work_core::Event;
use temet_work_core::machine::MachineView;

const FILE: &str = r#"# My machine.

[[project]]
id = "rota"  # the clocks
repo = "github:ankh-morpork/rota"
path = "/home/vimes/src/rota"
authors = 2

[[milestone]]
of = "rota"
name = "Clocks"

[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"  # thinks hard

[[agent]]
id = "spare"
runtime = "claude"
model = "sonnet"
effort = "low"
escalate_to = "deep"

[[group]]
id = "watch"
projects = ["rota"]  # what it takes
does = ["refine", "author"]
agent = "deep"
"#;

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|s| (*s).to_string()).collect()
}

fn change(kind: &str, verb: &str, id: &str, w: &[&str]) -> MachineChange {
    MachineChange::parse(kind, verb, id, &words(w)).expect("parses")
}

#[test]
fn an_edit_keeps_the_comments_and_order_and_names_what_it_did() {
    let mut text = format!(
        "{FILE}\n[[machine]]\nid='pseudopolis'\nslots=3\n[[machine.checkout]]\nproject='rota'\nfolders_in='/srv'\n"
    );
    for (key, value) in [
        ("sessions", "4"),
        ("commands", "1"),
        ("accept", "rota"),
        ("disk_free_min", "10"),
        ("disk_free_stop", "5"),
        ("runtimes", "claude,codex"),
        ("checkout.rota.path", "/yard/rota"),
        ("checkout.rota.authors", "main"),
    ] {
        text = edit(
            &text,
            &change("machine", "set", "pseudopolis", &[key, value]),
        )
        .unwrap()
        .text;
    }
    assert!(!text.contains("slots=") && text.starts_with(FILE));
    let parsed = crate::config::Config::parse(&text).unwrap();
    let limits = &parsed.machines[0].limits;
    assert_eq!(
        (limits.sessions, limits.commands, limits.disk_free_min),
        (Some(4), Some(1), Some(10))
    );
    assert_eq!(limits.disk_free_stop, Some(5));
    assert_eq!(
        limits.runtimes,
        Some(vec!["claude".to_string(), "codex".to_string()])
    );
    let without = edit(&text, &change("project", "remove", "rota", &[])).unwrap();
    assert!(!without.text.contains("pseudopolis"));
    let checkout = &parsed.projects[0].checkouts[0];
    assert_eq!(checkout.path, "/yard/rota");
    assert_eq!(checkout.authors, Authors::Main);
    for key in [
        "sessions",
        "commands",
        "disk_free_stop",
        "disk_free_min",
        "accept",
        "runtimes",
    ] {
        text = edit(
            &text,
            &change("machine", "set", "pseudopolis", &[key, "unset"]),
        )
        .unwrap()
        .text;
    }
    assert_eq!(
        crate::config::Config::parse(&text).unwrap().machines[0].limits,
        Default::default()
    );
    let ok = |c: MachineChange| edit(FILE, &c).unwrap_or_else(|e| panic!("{e}"));
    let removed = ok(change("project", "remove", "rota", &[]));
    assert!(!removed.text.contains("rota\"\nrepo") && !removed.text.contains("[[milestone]]"));
    assert!(
        removed.text.starts_with("# My machine.") && removed.text.contains("projects = []"),
        "{}",
        removed.text
    );
    assert_eq!(
        removed.done,
        "removed project rota; took it out of group watch; removed its 1 [[milestone]] table(s)"
    );
    let set = ok(change("group", "set", "watch", &["projects=rota,clacks"]));
    assert!(
        set.text
            .contains("projects = [\"rota\", \"clacks\"]  # what it takes"),
        "{}",
        set.text
    );
    let effort = ok(change("agent", "set", "deep", &["effort=max"]));
    assert!(effort.text.contains("effort = \"max\"  # thinks hard"));
    let none = ok(change("agent", "set", "deep", &["effort="]));
    assert!(!none.text.contains("thinks hard"));
    let added = ok(change(
        "agent",
        "add",
        "third",
        &["runtime=claude", "model=opus", "effort=high"],
    ));
    assert!(
        added
            .text
            .ends_with("effort = \"high\"  # how hard it thinks, as the runtime names it\n")
            || added.text.contains("id = \"third\""),
        "{}",
        added.text
    );
    let path = ok(change(
        "project",
        "set",
        "rota",
        &["authors=main", "path=/srv/rota"],
    ));
    assert!(path.text.contains("authors = \"main\"") && path.text.contains("/srv/rota"));
    for (c, why) in [
        (
            change("project", "remove", "nobody", &[]),
            "no [[project]] nobody",
        ),
        (
            change("agent", "remove", "deep", &[]),
            "still named by group watch, agent spare",
        ),
        (
            change("group", "remove", "nobody", &[]),
            "no [[group]] nobody",
        ),
    ] {
        let got = edit(FILE, &c).unwrap_err();
        assert!(got.contains(why), "{got}");
    }
    assert!(edit("[[project", &change("project", "remove", "a", &[])).is_err());
    let routed =
        format!("{FILE}\n[[route]]\nid = \"nights\"\nprojects = [\"rota\"]\nuse = [\"spare\"]\n");
    for (c, why) in [
        (
            change("agent", "remove", "spare", &[]),
            "still named by route nights",
        ),
        (
            change("project", "remove", "rota", &[]),
            "route nights is for project rota alone",
        ),
    ] {
        let got = edit(&routed, &c).unwrap_err();
        assert!(got.contains(why), "{got}");
    }

    let nested = r#"[[project]]
id = "rota"
repo = "github:ankh-morpork/rota"
path = "/home/vimes/src/rota"

[[project.checkout]]
machine = "mac"
path = "/Users/vimes/rota"

[[project]]
id = "clacks"
repo = "github:ankh-morpork/clacks"
path = "/home/vimes/src/clacks"

[[agent]]
id = "deep"
runtime = "claude"
model = "opus"

[[group]]
id = "watch"
projects = [
    "rota",  # first
    "clacks",
]  # both
does = ["refine"]
agent = "deep"

[group.agents]
reviewer = "deep"
"#;
    let gone = edit(nested, &change("project", "remove", "rota", &[]))
        .unwrap_or_else(|e| panic!("{e}"))
        .text;
    assert!(
        !gone.contains("rota\"\nrepo") && !gone.contains("project.checkout"),
        "{gone}"
    );
    assert!(
        gone.contains("projects = [\"clacks\"]  # both\ndoes")
            && gone.contains("[group.agents]\nreviewer = \"deep\"\n"),
        "{gone}"
    );
    assert!(gone.parse::<toml::Table>().is_ok(), "{gone}");
    let named = edit(nested, &change("agent", "remove", "deep", &[])).unwrap_err();
    assert!(named.contains("still named by group watch"), "{named}");
    let more = edit(nested, &change("group", "set", "watch", &["name=Night"]))
        .unwrap_or_else(|e| panic!("{e}"))
        .text;
    assert!(
        more.contains("name = \"Night\"  # ") && more.contains("\n\n[group.agents]"),
        "{more}"
    );
}

#[test]
fn the_file_written_from_the_world_reads_back_to_its_projects_groups_agents_and_routes() {
    let path = std::path::Path::new("config.toml");
    let mut world = World {
        worktrees: Some("/srv/worktrees".into()),
        ..World::default()
    };
    let config = crate::config::Config::parse(FILE).expect("parses");
    let (applied, _) = world.clone().replay_onto(&config.events(&world));
    world = applied;
    world.listed_agents = config
        .agents
        .iter()
        .map(|a| temet_work_core::machine::ListedAgent {
            id: a.id.clone(),
            runtime: a.runtime.clone(),
            model: a.model.clone(),
            effort: a.effort.clone(),
            escalate_to: a.escalate_to.clone(),
        })
        .collect();
    let written = from_world(&world);
    let again = crate::config::Config::parse(&written).unwrap_or_else(|e| panic!("{e}\n{written}"));
    let back = crate::config::prepare_listed(&world, path, &written);
    assert_eq!(
        back.as_ref().map(|p| {
            let listed = |e: &&Event| !matches!(e, Event::MachineListed { .. });
            p.events()
                .iter()
                .filter(listed)
                .cloned()
                .collect::<Vec<_>>()
        }),
        Ok(Vec::new()),
        "{written}"
    );
    let (ids, back_ids): (Vec<_>, Vec<_>) = (
        config
            .projects
            .iter()
            .map(|p| p.id.clone())
            .collect::<Vec<_>>(),
        again
            .projects
            .iter()
            .map(|p| p.id.clone())
            .collect::<Vec<_>>(),
    );
    assert_eq!(ids, back_ids);
    assert_eq!(again.agents.len(), 2);
    assert_eq!(again.agents[1].escalate_to.as_deref(), Some("deep"));
    let routed = crate::config::Config::parse(&format!(
        "{FILE}\n[[route]]\nid = \"nights\"\npriority = -2\nroles = [\"author\"]\n\
         projects = [\"rota\"]\nstages = [\"mend\"]\nmachines = [\"local\"]\n\
         use = [\"spare\", \"deep\"]\n\
         [[route]]\nid = \"bells\"\nroles = [\"schedule\", \"summary\"]\nuse = [\"deep\"]\n"
    ))
    .expect("parses");
    let here = world.here().clone();
    let listing = routed.listing(&world);
    world.listings.insert(here, listing);
    let written = from_world(&world);
    let again = crate::config::Config::parse(&written).unwrap_or_else(|e| panic!("{e}\n{written}"));
    assert_eq!(again.routes, routed.routes, "{written}");
    let machine = MachineView::of(&world);
    assert_eq!(machine.projects[0].authors, "2");
    assert_eq!(machine.projects[0].path, "/home/vimes/src/rota");
}
