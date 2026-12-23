use super::*;
use crate::ids::MachineId;

#[test]
fn a_stage_continues_only_an_earlier_session_stage_of_its_flow() {
    let flow = |implement: &str| {
        format!(
            "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'inspect'\nreviewers = ['vimes']\n\
             [[stage]]\nname = 'implement'\ncheckout = 'worktree'\n{implement}\n\
             [[stage]]\nname = 'polish'\n"
        )
    };
    let read = parse(&flow("continues = 'plan'")).expect("a flow with the key");
    assert!(read.unread.is_empty(), "{:?}", read.unread);
    let continues = |f: &Flow| f.stage_by_name("implement").unwrap().continues.clone();
    assert_eq!(continues(&read).as_deref(), Some("plan"));
    assert_eq!(continues(&parse(&flow("")).unwrap()), None);
    let fix = "name an earlier session stage, or remove continues";
    for (keys, why) in [
        (
            "continues = 'design'",
            format!("implement: continues \"design\", which is not a stage of this flow; {fix}"),
        ),
        (
            "continues = ''",
            format!("implement: continues \"\", which is not a stage of this flow; {fix}"),
        ),
        (
            "continues = 'implement'",
            format!("implement: continues \"implement\", which does not come before it; {fix}"),
        ),
        (
            "continues = 'polish'",
            format!("implement: continues \"polish\", which does not come before it; {fix}"),
        ),
        (
            "continues = 'plan'\nafter = []",
            format!("implement: continues \"plan\", which does not come before it; {fix}"),
        ),
        (
            "continues = 'inspect'",
            format!("implement: continues \"inspect\", which runs no session of its own; {fix}"),
        ),
        (
            "continues = 'plan'\nreviewers = ['angua']",
            "implement: only a session stage continues another; remove continues".into(),
        ),
    ] {
        assert_eq!(parse(&flow(keys)), Err(why), "{keys}");
    }
}

#[test]
fn run_stage_keys_default_machine_to_local_and_parse_check_and_on_revise() {
    let file = "[[stage]]\nname = 'merge'\nmerge = true\n[[stage]]\nname = 'deploy'\nrun = 'make deploy'\non = 'morpork'\n";
    let flow = parse(file).expect("flow");
    assert_eq!(
        flow.after_merge(),
        vec![Run {
            command: "make deploy".into(),
            on: MachineId::new("morpork"),
            timeout_minutes: 60,
            check: None,
        }]
    );
    assert_eq!(
        parse(&format!("{file}timeout_minutes = 7\n"))
            .expect("flow")
            .after_merge()[0]
            .timeout_minutes,
        7
    );
    let local = parse(&file.replace("on = 'morpork'", "check = 'make verify'")).unwrap();
    let command = &local.after_merge()[0];
    assert_eq!(command.on, MachineId::new(crate::world::LOCAL));
    assert_eq!(command.check.as_deref(), Some("make verify"));
    let definition = "[[stage]]\nname = 'plan'\n[[stage]]\nname = 'integration'\nrun = 'make'\ncheck = 'make test'\non_revise = 'plan'\n";
    let graph = parse(&format!("{definition}{file}")).unwrap();
    assert!(graph.unread.is_empty(), "{:?}", graph.unread);
    assert_eq!(graph.after_merge(), flow.after_merge());
    assert_eq!(graph.revise_target("integration").unwrap().name, "plan");
    assert_eq!(
        graph
            .stage_by_name("integration")
            .unwrap()
            .check
            .as_ref()
            .unwrap()
            .command,
        "make test"
    );
    assert!(parse(&definition.replace("make test", " ")).is_err());
    assert!(parse(&definition.replace("on_revise = 'plan'", "on_revise = 'missing'")).is_err());
    assert!(parse(&file.replace("on = 'morpork'", "on = ''")).is_err());
    let deploy = r#"[[stage]]
name = "merge"
merge = "squash"
[[stage]]
name = "deploy"
run = 'scripts/deploy-everywhere "$1"'
machine = "morpork"
"#;
    assert!(
        parse(deploy)
            .expect_err("legacy machine key")
            .contains("on")
    );
    let migrated = parse(&deploy.replace("machine =", "on =")).expect("deploy stage");
    assert_eq!(
        migrated.after_merge()[0].command,
        r#"scripts/deploy-everywhere "$1""#
    );
    assert_eq!(migrated.after_merge()[0].on, MachineId::new("morpork"));
    for timeout in ["0", "-1", "'7'"] {
        assert!(
            parse(&format!("{file}timeout_minutes = {timeout}\n")).is_err(),
            "{timeout}"
        );
    }
}
