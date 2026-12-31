use super::*;
use crate::ids::MachineId;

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
    let marked = parse(&format!("{file}started_by = 'person'\n")).unwrap();
    assert_eq!(marked.unread, [("deploy".into(), "started_by".into())]);
    assert!(!marked.stage_by_name("deploy").unwrap().started_by_person);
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
