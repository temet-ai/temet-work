//! The example machine file in `docs/settings.md`, loaded as a configuration
//! and run by this build's runtimes: what each group's agents are started with.

#![cfg(all(
    feature = "harness-claude",
    feature = "harness-codex",
    feature = "harness-gemini",
    feature = "harness-opencode"
))]

use temet_work::config::Config;
use temet_work_core::ids::{AgentId, GroupId, IssueId, MilestoneId};
use temet_work_core::model::Role;
use temet_work_core::{Effect, Event, Outcome, World};

/// The first TOML block in `docs/settings.md` that names an `[[agent]]`: an
/// example of the machine file.
fn example() -> &'static str {
    include_str!("../../docs/settings.md")
        .split("```toml\n")
        .skip(1)
        .filter_map(|b| b.split_once("```").map(|(block, _)| block))
        .find(|block| block.contains("[[agent]]"))
        .expect("docs/settings.md has an example machine file with an [[agent]]")
}

/// Each role a group of the example does starts as its agent: the agent's own
/// program, with its model, and no other agent's model.
#[test]
fn the_documented_example_gives_each_runtime_only_its_own_model() {
    let config = Config::parse(example()).expect("the example loads");
    let mut runtime = temet_work::parts()
        .into_iter()
        .find(|p| p.id() == "harness")
        .expect("the harness part");
    let mut world = World::default();
    world
        .catalog
        .extend(runtime.choices().into_iter().map(|c| (c.key.clone(), c)));
    config.check_build(&world).expect("this build runs it");
    for event in config.events(&world) {
        world.apply(&event);
    }
    assert!(!config.groups.is_empty(), "the example has a group");
    let models: Vec<&str> = config.agents.iter().map(|a| a.model.as_str()).collect();
    let mut argv = |effect: Effect, world: &World| -> Vec<String> {
        let Outcome::Done { effects, .. } = runtime.carry_out(&effect, world, 0) else {
            panic!("{effect:?} was not carried out");
        };
        let [Effect::Run { program, .. }] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        let mut kept = Vec::new();
        let mut args = program.argv[..program.argv.len() - 1].iter();
        while let Some(a) = args.next() {
            if a == "--session-id" {
                args.next();
            } else {
                kept.push(a.clone());
            }
        }
        kept
    };
    for (n, g) in config.groups.iter().enumerate() {
        let group = GroupId::new(&g.id);
        let on = g
            .projects
            .first()
            .or(g.areas.first())
            .expect("the group takes issues from a project or an area");
        let issue = IssueId::new(on, (n + 1).to_string());
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "Mend the clock".into(),
            milestone: g.milestones.first().map(MilestoneId::new),
            depends_on: vec![],
            order: n as u64 + 1,
            from_outside: false,
            closed: false,
        });
        for (role, agent) in config.agents_of(g) {
            let effect = if role == Role::Investigator {
                world.apply(&Event::InvestigationStarted {
                    group: group.clone(),
                    agent: AgentId::new(format!("investigator-{}", n + 1)),
                    at_ms: 0,
                });
                Effect::Investigate {
                    group: group.clone(),
                }
            } else {
                Effect::StartAgent {
                    group: group.clone(),
                    role,
                    issue: issue.clone(),
                    folder: None,
                }
            };
            let args = argv(effect, &world);
            let what = format!(
                "group {}'s {}s, agent {}: {args:?}",
                g.id,
                role.name(),
                agent.id
            );
            assert_eq!(args[0], agent.runtime, "{what}");
            let named: Vec<&str> = args
                .iter()
                .map(|a| a.split_once('#').map_or(a.as_str(), |(m, _)| m))
                .collect();
            assert!(named.contains(&agent.model.as_str()), "{what}");
            for other in models.iter().filter(|m| **m != agent.model) {
                assert!(!named.contains(other), "{other} in {what}");
            }
        }
    }
}

#[test]
fn creation_examples_are_requests() {
    let examples = include_str!("../../docs/commands.md")
        .split_once("milestone write finishes, an issue can name that milestone.")
        .unwrap()
        .1
        .split("```json")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap();
    let commands: Vec<_> = examples
        .trim()
        .lines()
        .map(|line| {
            serde_json::from_str::<temet_work_core::Request>(line)
                .expect(line)
                .command
        })
        .collect();
    use temet_work_core::{Command, write::Write};
    assert!(
        matches!(&commands[..],[Command::File {labels,..},Command::Write {write:Write::Milestone {title,..},..},Command::Write {write:Write::Issue {milestone_name:Some(name),..},..}] if labels==&["parade"] && name==title)
    );
}
