use super::*;
use temet_work_core::files::{File, KEYS};
use temet_work_core::ids::FolderId;
use temet_work_core::settings::{Choice, Takes};

/// A machine file in the new shape: one project in worktrees, one agent, one
/// group that does every stage but investigate.
const ROTA: &str = r#"
[[project]]
id = "rota"
repo = "github:ankh-morpork/rota"
path = "/home/vimes/src/rota"
authors = 2

[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"

[[group]]
id = "watch"
name = "Night watch"
projects = ["rota"]
milestones = ["Clocks"]
does = ["refine", "author", "review", "arbitrate"]
agent = "deep"
"#;

/// A world whose worktrees folder is `/srv/worktrees`.
fn world() -> World {
    World {
        worktrees: Some("/srv/worktrees".into()),
        ..World::default()
    }
}

/// A world that knows the runtimes claude, codex, gemini and opencode and
/// what each takes, as the harness part says.
fn runtimes() -> World {
    let mut w = world();
    let takes = |efforts: &[&str], models: &[&str]| Takes {
        models: models.iter().map(|m| (*m).to_string()).collect(),
        efforts: efforts.iter().map(|e| (*e).to_string()).collect(),
        permissions: vec!["auto".into(), "plan".into()],
    };
    w.catalog.insert(
        "runtime".into(),
        Choice {
            key: "runtime".into(),
            allowed: vec![
                "claude".into(),
                "codex".into(),
                "gemini".into(),
                "opencode".into(),
            ],
            default: Some("claude".into()),
            takes: [
                (
                    "claude",
                    takes(
                        &["low", "medium", "high", "xhigh", "max"],
                        &["opus", "sonnet", "claude-*"],
                    ),
                ),
                (
                    "codex",
                    takes(&["minimal", "low", "medium", "high", "xhigh"], &["gpt-*"]),
                ),
                ("gemini", takes(&[], &["gemini-*"])),
                ("opencode", takes(&["low", "medium", "high"], &["*/*"])),
            ]
            .into_iter()
            .map(|(r, t)| (r.to_string(), t))
            .collect(),
            accounts: Vec::new(),
            resumes: Vec::new(),
        },
    );
    w
}

fn world_of(text: &str) -> World {
    let config = Config::parse(text).expect("parse");
    let (world, _) = world().replay_onto(&config.events(&world()));
    assert_eq!(config.events(&world), vec![], "nothing new the second time");
    world
}

#[test]
fn a_machine_file_is_read_checked_and_changed() {
    cases![
        web_daemon_host_and_listen_are_read_and_a_bad_one_is_refused_naming_its_key,
        projects_become_their_folders_and_a_bad_path_or_id_is_refused,
        each_key_and_setting_belongs_to_one_file_and_an_old_one_is_named,
        groups_and_agents_are_held_to_their_roles_runtimes_and_ladders,
        apply_and_the_machine_tables_reach_the_world_or_change_nothing,
        accounts_are_read_kept_and_refused,
        variants_are_read_with_their_pieces_and_a_piece_that_cannot_run_is_refused,
        config_commands_make_the_events_of_the_matching_file_save,
    ];
}

fn web_daemon_host_and_listen_are_read_and_a_bad_one_is_refused_naming_its_key() {
    cases![
        reads_where_the_status_page_is_served,
        a_file_without_web_serves_no_page,
        a_web_that_is_no_address_and_port_is_refused_naming_the_key,
        reads_the_daemon_host,
        reads_listen_as_an_address_and_a_port,
        a_listen_that_is_not_an_address_and_a_port_is_refused_naming_the_key,
        no_listen_is_none,
    ];
}

fn projects_become_their_folders_and_a_bad_path_or_id_is_refused() {
    cases![
        a_project_with_authors_gets_that_many_worktrees_of_its_checkout,
        lowering_authors_lets_the_extra_worktrees_go_and_main_is_the_checkout_itself,
        a_checkout_on_another_machine_gets_its_worktrees_there,
        folders_in_gives_the_checkout_at_folders_in_slash_id_cloned_when_missing,
        a_project_that_starts_paused_is_paused_as_it_is_added_and_never_again,
        path_and_folders_in_together_or_neither_are_refused,
        a_folders_in_that_is_not_a_whole_path_is_refused,
        no_two_authors_share_a_path,
        a_folder_of_an_older_log_the_file_no_longer_lists_leaves_once_its_issue_finishes,
        a_project_id_that_is_not_a_plain_name_is_refused_as_its_worktrees_folder_would_leave_the_root,
    ];
}

fn each_key_and_setting_belongs_to_one_file_and_an_old_one_is_named() {
    cases![
        a_file_in_the_old_shape_stops_the_start_naming_each_old_key_and_its_replacement,
        every_setting_is_accepted_in_one_file_and_refused_in_the_other_naming_its_file,
        the_project_files_tracker_in_a_settings_table_names_the_project_file,
        a_key_of_the_project_file_in_a_project_entry_names_the_project_file,
        every_key_a_file_writes_carries_the_tables_comment,
        the_files_settings_are_this_machines_and_an_old_files_model_is_unset,
        a_persons_runtime_or_model_set_before_is_named_as_replaced,
    ];
}

fn groups_and_agents_are_held_to_their_roles_runtimes_and_ladders() {
    cases![
        a_group_says_what_it_does_with_an_agent_for_each_role,
        a_group_may_name_one_agent_for_all_roles_and_another_for_one,
        two_groups_that_do_one_stage_for_one_project_and_milestone_are_refused,
        an_effort_or_model_the_agents_runtime_does_not_take_is_refused_naming_what_it_takes,
        a_permission_an_agents_runtime_does_not_take_is_refused,
        routes_reach_the_listing_with_their_ladders_and_a_save_changes_them,
        a_route_that_cannot_be_followed_is_refused_naming_it,
        an_agents_escalate_to_reaches_each_role_it_runs_with_the_ladder_behind_it,
        an_escalate_to_that_names_no_agent_or_comes_back_on_itself_is_refused,
        an_agent_on_a_ladder_is_held_to_its_runtime_and_the_effort_cap_to_an_effort_a_runtime_takes,
    ];
}

fn apply_and_the_machine_tables_reach_the_world_or_change_nothing() {
    cases![
        only_a_changed_personal_schedule_is_published,
        apply_sets_the_daemon_host_and_a_file_without_one_takes_it_away,
        a_machines_disk_free_min_reaches_the_world_and_a_save_without_it_takes_it_away,
        a_machines_slots_are_logged_first_and_a_save_without_them_takes_them_away,
        a_machine_table_takes_a_checkouts_machine_and_refuses_a_twin_an_unknown_key_and_zero,
        apply_refuses_an_old_file_or_a_key_it_does_not_know_and_changes_nothing,
        apply_refuses_a_file_that_leaves_the_build_unable_to_start_and_applies_none_of_it,
    ];
}

fn accounts_are_read_kept_and_refused() {
    cases![
        accounts_are_read_on_this_machine_by_default_and_become_events_once,
        an_account_is_refused_for_a_relative_folder_a_shared_folder_a_twin_or_an_unknown_machine,
        an_account_of_a_runtime_that_takes_none_or_a_setting_naming_an_undeclared_one_is_refused,
        an_account_list_is_kept_as_one_value_with_commas,
        an_unquoted_runtimes_list_reads_as_that_runtimes_account_setting,
    ];
}

fn variants_are_read_with_their_pieces_and_a_piece_that_cannot_run_is_refused() {
    cases![
        variants_are_read_with_their_pieces_and_become_events_once,
        a_variants_text_may_come_from_a_file_read_each_time,
        a_config_piece_under_a_session_folder_is_refused,
        a_variant_piece_that_cannot_be_run_is_refused_when_the_file_is_read,
        a_setting_naming_an_undeclared_variant_is_refused,
    ];
}

fn reads_where_the_status_page_is_served() {
    let c = Config::parse("web = \"100.64.0.1:8040\"\n").expect("config");
    assert_eq!(c.web, Some("100.64.0.1:8040".parse().expect("an address")));
    let six = Config::parse("web = \"[::1]:8040\"\n").expect("config");
    assert_eq!(six.web, Some("[::1]:8040".parse().expect("an address")));
}

fn a_file_without_web_serves_no_page() {
    assert_eq!(Config::parse("").expect("config").web, None);
}

fn a_web_that_is_no_address_and_port_is_refused_naming_the_key() {
    for bad in ["\"100.64.0.1\"", "\"the-shades:8040\"", "\"\"", "8040"] {
        let e = Config::parse(&format!("web = {bad}\n")).expect_err(bad);
        assert!(e.starts_with("web "), "{bad}: {e}");
    }
}

fn reads_the_daemon_host() {
    let c = Config::parse("daemon_host = \"omit\"\n").expect("config");
    assert_eq!(c.daemon_host.as_deref(), Some("omit"));
    assert_eq!(Config::parse("").expect("config").daemon_host, None);
}

fn reads_listen_as_an_address_and_a_port() {
    for address in ["100.64.0.2:7420", "[::1]:7420"] {
        let c = Config::parse(&format!(r#"listen = "{address}""#)).expect("config");
        assert_eq!(
            c.listen,
            Some(Listen {
                address: address.parse().expect("address"),
                tls: None
            }),
            "{address}"
        );
    }
    let c = Config::parse(r#"listen = { address = "[::1]:7420", certificate = "/srv/tls.crt", key = "/srv/tls.key" }"#).expect("TLS config");
    assert_eq!(
        c.listen,
        Some(Listen {
            address: "[::1]:7420".parse().expect("address"),
            tls: Some(crate::tls::Files::beside(Path::new("/srv/token"))),
        })
    );
    for (fields, missing) in [
        (
            r#"address = "[::1]:7420", certificate = "/srv/tls.crt""#,
            "key",
        ),
        (
            r#"address = "[::1]:7420", key = "/srv/tls.key""#,
            "certificate",
        ),
        (r#"address = "[::1]:7420""#, "certificate"),
        (
            r#"certificate = "/srv/tls.crt", key = "/srv/tls.key""#,
            "address",
        ),
        (
            r#"address = "[::1]:7420", key = "/srv/tls.key", cert = "/srv/tls.crt""#,
            "cert",
        ),
    ] {
        let error = Config::parse(&format!("listen = {{ {fields} }}")).expect_err(fields);
        assert!(
            error.contains("listen") && error.contains(missing),
            "{fields}: {error}"
        );
    }
}

fn a_listen_that_is_not_an_address_and_a_port_is_refused_naming_the_key() {
    for bad in [
        "listen = \"pseudopolis.invalid:7420\"",
        "listen = \"100.64.0.2\"",
        "listen = \"100.64.0.2:port\"",
        "listen = 7420",
    ] {
        let e = Config::parse(bad).expect_err(bad);
        assert!(
            e.starts_with("listen takes an address and a port"),
            "{bad}: {e}"
        );
    }
}

fn no_listen_is_none() {
    assert_eq!(Config::parse("").expect("config").listen, None);
}

fn a_project_with_authors_gets_that_many_worktrees_of_its_checkout() {
    let w = world_of(ROTA);
    let p = &w.projects[&ProjectId::new("rota")];
    assert_eq!(
        (p.tracker.as_str(), p.code_host.as_str(), p.repo.as_str()),
        ("github", "github", "ankh-morpork/rota")
    );
    let folders: Vec<(&str, &str, &FolderKind)> = w
        .folders
        .values()
        .map(|f| (f.id.0.as_str(), f.path.as_str(), &f.kind))
        .collect();
    let worktree = FolderKind::Worktree {
        checkout: "/home/vimes/src/rota".into(),
    };
    assert_eq!(
        folders,
        [
            ("rota/1", "/srv/worktrees/rota/1", &worktree),
            ("rota/2", "/srv/worktrees/rota/2", &worktree),
        ]
    );
    let g = &w.groups[&GroupId::new("watch")];
    assert_eq!(
        g.does,
        [Step::Refine, Step::Author, Step::Review, Step::Arbitrate]
    );
    let deep = AgentSpec {
        id: "deep".into(),
        runtime: "claude".into(),
        model: "opus".into(),
        effort: Some("high".into()),
        escalate_to: None,
    };
    assert_eq!(g.agents.len(), 4);
    assert!(g.agents.values().all(|a| *a == deep));
}

fn lowering_authors_lets_the_extra_worktrees_go_and_main_is_the_checkout_itself() {
    let w = world_of(ROTA);
    let one = Config::parse(&ROTA.replace("authors = 2", "authors = 1")).expect("parse");
    assert_eq!(
        one.events(&w),
        [Event::FolderRemoved {
            folder: FolderId::new("rota/2")
        }]
    );
    let main = Config::parse(&ROTA.replace("authors = 2", "authors = \"main\"")).expect("parse");
    let events = main.events(&w);
    let (w, _) = w.replay_onto(&events);
    let f = &w.folders[&FolderId::new("rota/main")];
    assert_eq!(
        (f.path.as_str(), &f.kind),
        ("/home/vimes/src/rota", &FolderKind::Main)
    );
    assert!(w.folders.values().filter(|f| !f.leaving).count() == 1);
}

fn a_checkout_on_another_machine_gets_its_worktrees_there() {
    let text = ROTA.replace(
        "authors = 2\n",
        "authors = 1\n\n[[project.checkout]]\nmachine = \"mac\"\npath = \"/Users/vimes/rota\"\nauthors = 2\n",
    );
    let w = world_of(&text);
    let on_mac: Vec<(&str, &str)> = w
        .folders
        .values()
        .filter(|f| f.machine.0 == "mac")
        .map(|f| (f.id.0.as_str(), f.path.as_str()))
        .collect();
    assert_eq!(
        on_mac,
        [
            ("rota@mac/1", "/srv/worktrees/rota/1"),
            ("rota@mac/2", "/srv/worktrees/rota/2")
        ]
    );
    assert!(
        w.folders
            .values()
            .filter(|f| f.machine.0 == "mac")
            .all(|f| f.kind
                == FolderKind::Worktree {
                    checkout: "/Users/vimes/rota".into()
                })
    );
}

fn a_project_that_starts_paused_is_paused_as_it_is_added_and_never_again() {
    let text = "[[project]]\nid = \"rota\"\nrepo = \"github:ankh-morpork/rota\"\n\
                path = \"/home/vimes/src/rota\"\nauthors = 1\nstart_paused = true\n";
    let config = Config::parse(text).expect("reads");
    let rota = temet_work_core::ids::ProjectId::new("rota");
    let mut world = World::default();
    let events = config.events(&world);
    let added = events
        .iter()
        .position(|e| matches!(e, Event::ProjectAdded { project, .. } if *project == rota));
    let next = &events[added.expect("it is added") + 1];
    assert_eq!(
        next,
        &Event::ProjectPaused {
            project: rota.clone()
        }
    );
    for event in &events {
        world.apply(event);
    }
    assert!(world.project_paused(&rota));
    world.apply(&Event::ProjectStarted {
        project: rota.clone(),
    });
    let again = config.events(&world);
    assert!(
        !again
            .iter()
            .any(|e| matches!(e, Event::ProjectPaused { .. })),
        "a person's start is kept: {again:?}"
    );
    let why = Config::parse(&text.replace("true", "\"yes\"")).expect_err("no word");
    assert!(why.contains("start_paused is true or false"), "{why}");
}

fn folders_in_gives_the_checkout_at_folders_in_slash_id_cloned_when_missing() {
    let text = ROTA
        .replace(
            "path = \"/home/vimes/src/rota\"\nauthors = 2",
            "folders_in = \"/home/vimes/src/\"\nauthors = 3",
        )
        .replace(
            "authors = 3\n",
            "authors = 3\n\n[[project.checkout]]\nmachine = \"mac\"\nfolders_in = \"/Users/vimes/src\"\nauthors = 1\n",
        );
    let config = Config::parse(&text).expect("parse");
    let p = &config.projects[0];
    assert_eq!((p.path.as_str(), p.clones), ("/home/vimes/src/rota", true));
    let specs = config.folders(Path::new("/srv/worktrees"));
    let here = FolderKind::Worktree {
        checkout: "/home/vimes/src/rota".into(),
    };
    let there = FolderKind::Worktree {
        checkout: "/Users/vimes/src/rota".into(),
    };
    let got: Vec<(&str, &FolderKind, bool)> = specs
        .iter()
        .map(|f| (f.id.as_str(), &f.kind, f.clones))
        .collect();
    assert_eq!(
        got,
        [
            ("rota/1", &here, true),
            ("rota/2", &here, true),
            ("rota/3", &here, true),
            ("rota@mac/1", &there, true),
        ]
    );
    let w = world_of(&text);
    assert!(w.folders.values().all(|f| f.clones));
    let events = config.events(&world());
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::FolderClones { clones: true, .. }))
            .count(),
        4
    );
    let given = Config::parse(ROTA).expect("parse");
    let (w, _) = world().replay_onto(&config.events(&world()));
    assert!(given.events(&w).contains(&Event::FolderClones {
        folder: FolderId::new("rota/1"),
        clones: false,
    }));
    assert!(
        Config::parse(ROTA)
            .expect("parse")
            .folders(Path::new("/srv/worktrees"))
            .iter()
            .all(|f| !f.clones)
    );
}

fn path_and_folders_in_together_or_neither_are_refused() {
    let both = ROTA.replace(
        "authors = 2\n",
        "authors = 2\nfolders_in = \"/home/vimes/src\"\n",
    );
    let why = Config::parse(&both).expect_err("both");
    assert!(
        why.contains("[[project]] rota has both path and folders_in"),
        "{why}"
    );
    let neither = ROTA.replace("path = \"/home/vimes/src/rota\"\n", "");
    let why = Config::parse(&neither).expect_err("neither");
    assert!(
        why.contains("[[project]] rota has neither path nor folders_in"),
        "{why}"
    );
    let checkout = ROTA.replace(
        "authors = 2\n",
        "authors = 2\n\n[[project.checkout]]\nmachine = \"mac\"\npath = \"/Users/vimes/rota\"\nfolders_in = \"/Users/vimes/src\"\n",
    );
    let why = Config::parse(&checkout).expect_err("both in a checkout");
    assert!(
        why.contains(
            "[[project]] rota, a [[project.checkout]] on mac has both path and folders_in"
        ),
        "{why}"
    );
}

fn a_folders_in_that_is_not_a_whole_path_is_refused() {
    let text = ROTA.replace("path = \"/home/vimes/src/rota\"", "folders_in = \"src\"");
    let why = Config::parse(&text).expect_err("relative");
    assert!(
        why.contains("[[project]] rota folders_in src is not a whole path"),
        "{why}"
    );
}

/// The machine file in the old shape, in its parts.
const OLD: &str = r#"
[[project]]
id = "temet-work"
tracker = "github"
name = "temet-ai/temet-work"

[[folder]]
id = "temet-work-1"
project = "temet-work"
path = "/srv/temet-work-1"

[[group]]
id = "core"
projects = ["temet-work"]
milestones = ["Next"]
model = "sonnet"
"#;

fn a_file_in_the_old_shape_stops_the_start_naming_each_old_key_and_its_replacement() {
    let why = Config::parse(OLD).expect_err("old shape");
    for (old, new) in [
        ("[[folder]] (temet-work-1)", "authors = N"),
        (
            "[[project]] temet-work name",
            "repo = \"github:temet-ai/temet-work\"",
        ),
        ("[[project]] temet-work tracker", "[project] tracker"),
        ("[[group]] core has no does", "does = [\"refine\""),
        ("[[group]] core model = \"sonnet\"", "[[agent]]"),
    ] {
        assert!(why.contains(old) && why.contains(new), "{old}: {why}");
    }
    assert_eq!(why.matches("\n- ").count(), 5, "one line each: {why}");
}

fn every_setting_is_accepted_in_one_file_and_refused_in_the_other_naming_its_file() {
    let rota = |settings: &str| format!("{ROTA}\n[settings]\n{settings}\n");
    for spec in settings::specs() {
        let value = match spec.kind {
            settings::Kind::Flag => "true".to_string(),
            settings::Kind::Count(min) => (min + 1).to_string(),
            settings::Kind::OneOf(words) => format!("\"{}\"", words[0]),
            settings::Kind::Text if spec.key == "notify" => "\"env:HOOK\"".to_string(),
            settings::Kind::Text => "\"x\"".to_string(),
            settings::Kind::Ratio => "1.5".to_string(),
        };
        let key = files::home(spec.key);
        let machine = match spec.key {
            "worktree_cap" => Config::parse(&ROTA.replace(
                "authors = 2",
                "authors = 2\n[project.settings]\nworktree_cap = 2",
            )),
            "warm" | "warm_life" => Config::parse(&ROTA.replace(
                "authors = 2",
                &format!("authors = 2\n[project.settings]\n{} = {value}", spec.key),
            )),
            "webhook_channel" | "notify" | "case_test" => Config::parse(&ROTA.replace(
                "authors = 2\n",
                &format!("authors = 2\n{} = {value}\n", spec.key),
            )),
            k => Config::parse(&rota(&format!("{k} = {value}"))),
        };
        let project = match key {
            Some(k) if k.file == File::Project && k.table == "briefs" => {
                files::parse_project(&format!("[briefs]\nreviewer = {value}\n"))
            }
            Some(k) if k.file == File::Project => {
                files::parse_project(&format!("[{}]\n{} = {value}\n", k.table, k.name))
            }
            _ => files::parse_project(&format!("[checks]\n{} = {value}\n", spec.key)),
        };
        match key.map(|k| k.file) {
            Some(File::Project) => {
                project.unwrap_or_else(|e| panic!("{}: {e}", spec.key));
                let why = machine.expect_err(spec.key);
                assert!(why.contains("project file"), "{}: {why}", spec.key);
            }
            Some(File::Machine) => {
                machine.unwrap_or_else(|e| panic!("{}: {e}", spec.key));
                let why = project.expect_err(spec.key);
                assert!(why.contains("machine file"), "{}: {why}", spec.key);
            }
            None => {
                let why = machine.expect_err(spec.key);
                assert!(why.contains("[[agent]]"), "{}: {why}", spec.key);
                let why = project.expect_err(spec.key);
                assert!(why.contains("[[agent]]"), "{}: {why}", spec.key);
            }
        }
    }
}

fn the_project_files_tracker_in_a_settings_table_names_the_project_file() {
    for text in [
        format!("{ROTA}\n[settings]\ntracker = \"github\"\n"),
        ROTA.replace(
            "authors = 2\n",
            "authors = 2\n\n[project.settings]\ntracker_project = \"WATCH\"\n",
        ),
    ] {
        let why = Config::parse(&text).expect_err("the project file's");
        assert!(
            why.contains("belongs in the project file") && why.contains("as [project] tracker"),
            "{why}"
        );
    }
}

fn a_key_of_the_project_file_in_a_project_entry_names_the_project_file() {
    let text = ROTA.replace("authors = 2\n", "authors = 2\nsetup = \"uv sync\"\n");
    let why = Config::parse(&text).expect_err("setup is the project's");
    assert!(
        why.contains("project file") && why.contains("[checkout] setup"),
        "{why}"
    );
}

fn a_group_says_what_it_does_with_an_agent_for_each_role() {
    for (bad, said) in [
        (
            ROTA.replace(
                "does = [\"refine\", \"author\", \"review\", \"arbitrate\"]",
                "does = []",
            ),
            "does nothing",
        ),
        (
            ROTA.replace("\"arbitrate\"]", "\"arbitrate\", \"deploy\"]"),
            "no stage deploy",
        ),
        (
            ROTA.replace("agent = \"deep\"", "agents = { author = \"deep\" }"),
            "group watch does refine with no agent for its refiners",
        ),
        (
            ROTA.replace("agent = \"deep\"", "agent = \"shallow\""),
            "group watch's refiners, authors, reviewers and arbiters run as agent shallow, \
             which no [[agent]] is",
        ),
        (
            ROTA.replace(
                "agent = \"deep\"",
                "agent = \"deep\"\nagents = { reviewer = \"shallow\" }",
            ),
            "group watch's reviewers run as agent shallow, which no [[agent]] is",
        ),
        (
            ROTA.replace(
                "agent = \"deep\"",
                "agent = \"deep\"\nagents = { investigator = \"deep\" }",
            ),
            "names an agent for its investigators, but does not investigate",
        ),
        (
            ROTA.replace("effort = \"high\"\n", "effort = \"high\"\nrole = \"x\"\n"),
            "[[agent]] deep: [agent] role",
        ),
        (
            ROTA.replace("model = \"opus\"\n", ""),
            "[[agent]] deep has no model",
        ),
    ] {
        let why = Config::parse(&bad).expect_err(said);
        assert!(why.contains(said), "{said}: {why}");
    }
}

fn a_group_may_name_one_agent_for_all_roles_and_another_for_one() {
    let text = ROTA.replace(
        "agent = \"deep\"",
        "agent = \"deep\"\nagents = { author = \"coder\" }",
    ) + "\n[[agent]]\nid = \"coder\"\nruntime = \"codex\"\nmodel = \"gpt-5-codex\"\neffort = \"medium\"\n";
    let w = world_of(&text);
    let g = &w.groups[&GroupId::new("watch")];
    assert_eq!(g.agents[&Role::Author].id, "coder");
    assert_eq!(g.agents[&Role::Refiner].id, "deep");
}

fn two_groups_that_do_one_stage_for_one_project_and_milestone_are_refused() {
    let text = format!(
        "{ROTA}\n[[group]]\nid = \"planning\"\nprojects = [\"rota\"]\ndoes = [\"refine\"]\nagent = \"deep\"\n"
    );
    let why = Config::parse(&text).expect_err("both refine");
    assert!(
        why.contains("groups watch and planning both refine rota's Clocks issues"),
        "{why}"
    );
    let apart = text.replace(
        "does = [\"refine\"]",
        "milestones = [\"Bells\"]\ndoes = [\"refine\"]",
    );
    Config::parse(&apart).expect("other milestones");
    let research = text.replace("does = [\"refine\"]", "does = [\"investigate\"]");
    Config::parse(&research).expect("another stage");
}

fn an_effort_or_model_the_agents_runtime_does_not_take_is_refused_naming_what_it_takes() {
    let world = runtimes();
    let agent = |runtime: &str, model: &str, effort: Option<&str>| {
        let effort = effort.map_or_else(String::new, |e| format!("effort = \"{e}\"\n"));
        ROTA.replace(
            "runtime = \"claude\"\nmodel = \"opus\"\neffort = \"high\"\n",
            &format!("runtime = \"{runtime}\"\nmodel = \"{model}\"\n{effort}"),
        )
    };
    for (text, said) in [
        (
            agent("gemini", "gemini-2.5-pro", Some("high")),
            "gemini takes no effort; the runtimes that take one are claude, codex, opencode",
        ),
        (
            agent("claude", "opus", Some("minimal")),
            "minimal is not an effort claude takes; it takes low, medium, high, xhigh, max",
        ),
        (
            agent("codex", "gpt-5-codex", None),
            "agent deep has no effort: codex takes minimal, low, medium, high, xhigh",
        ),
        (
            agent("codex", "opus", Some("high")),
            "opus is not a model codex takes",
        ),
        (
            agent("hex", "x", None),
            "runtime \"hex\" is not in this build",
        ),
    ] {
        let config = Config::parse(&text).expect("well formed");
        let why = config.check_build(&world).expect_err(said);
        assert!(why.contains(said), "{said}: {why}");
    }
    let config = Config::parse(&agent("codex", "opus", Some("max"))).expect("well formed");
    assert_eq!(
        config.build_refused(&world),
        [
            "agent deep: opus is not a model codex takes; it takes gpt-*",
            "agent deep: max is not an effort codex takes; it takes minimal, low, medium, high, xhigh",
        ]
    );
    for text in [
        agent("gemini", "gemini-2.5-pro", None),
        agent("opencode", "openrouter/google/gemini-2.5-pro", Some("high")),
        agent("codex", "gpt-5-codex", Some("xhigh")),
    ] {
        Config::parse(&text)
            .expect("parse")
            .check_build(&world)
            .expect("taken");
    }
}

fn a_permission_an_agents_runtime_does_not_take_is_refused() {
    let text = format!("{ROTA}\n[settings]\npermission = \"bypassPermissions\"\n");
    let why = Config::parse(&text)
        .expect("parse")
        .check_build(&runtimes())
        .expect_err("claude here takes auto and plan");
    assert!(
        why.contains("permission bypassPermissions is not one claude takes"),
        "{why}"
    );
}

fn no_two_authors_share_a_path() {
    let root = Path::new("/srv/worktrees");
    let two = |second: &str| {
        Config::parse(&format!(
            "{ROTA}\n[[project]]\nid = \"klatch\"\nrepo = \"github:klatch/klatch\"\npath = \"{second}\"\n"
        ))
        .expect("parse")
    };
    for (path, said) in [
        (
            "/home/vimes/src/rota",
            "project rota and project klatch share the path /home/vimes/src/rota on this machine",
        ),
        (
            "/home/vimes/src/rota/vendor/klatch",
            "project klatch's path lies inside project rota's on this machine",
        ),
        (
            "/srv/worktrees/klatch",
            "project klatch: /srv/worktrees/klatch and /srv/worktrees",
        ),
    ] {
        let why = two(path).check_paths(root).expect_err(said);
        assert!(why.contains(said), "{said}: {why}");
    }
    two("/home/vimes/src/klatch")
        .check_paths(root)
        .expect("apart");
    let remote = ROTA.replace(
        "authors = 2\n",
        "authors = 2\n\n[[project.checkout]]\nmachine = \"mac\"\npath = \"/home/vimes/src/rota\"\n",
    );
    Config::parse(&remote)
        .expect("parse")
        .check_paths(root)
        .expect("another machine");
}

fn every_key_a_file_writes_carries_the_tables_comment() {
    let text = [
        files::write_machine_project(&files::MachineProject {
            id: "rota".into(),
            repo: "github:ankh-morpork/rota".into(),
            path: "/home/vimes/src/rota".into(),
            authors: Authors::Worktrees(3),
            start_paused: true,
        }),
        files::write_agent(&files::NewAgent {
            id: "deep".into(),
            runtime: "claude".into(),
            model: "opus".into(),
            effort: Some("high".into()),
        }),
        files::write_group(&files::NewGroup {
            id: "watch".into(),
            projects: vec!["rota".into()],
            does: vec![Step::Refine, Step::Author],
            agent: "deep".into(),
        }),
    ]
    .join("\n");
    Config::parse(&text).expect("it reads");
    let keys = files::commented_keys(&text);
    assert!(keys.len() >= 9, "{keys:?}");
    for (table, name, said) in keys {
        let k = KEYS
            .iter()
            .find(|k| k.file == File::Machine && k.table == table && k.name == name)
            .unwrap_or_else(|| panic!("{table}.{name} is in the table"));
        assert_eq!(said, k.comment, "{table}.{name}");
    }
}

fn the_files_settings_are_this_machines_and_an_old_files_model_is_unset() {
    let text = format!(
        "{ROTA}\n[settings]\nremind_after = 5\nunpushed_wait = 7\n\n[settings.reviewer]\npermission = \"plan\"\n"
    );
    let config = Config::parse(&text).expect("parse");
    let old = Event::SettingSet {
        scope: Scope::Project(ProjectId::new("rota")),
        role: None,
        key: "model.claude".into(),
        value: Value::Text("sonnet".into()),
        by: FILE.into(),
    };
    let (before, _) = world().replay_onto(&[old]);
    let events = config.events(&before);
    assert!(events.contains(&Event::SettingUnset {
        scope: Scope::Project(ProjectId::new("rota")),
        role: None,
        key: "model.claude".into(),
        by: FILE.into(),
    }));
    let (w, _) = before.replay_onto(&events);
    assert_eq!(
        w.settings[&(Scope::Global, None, "unpushed_wait".into())].value,
        Value::Number(7)
    );
    assert!(Config::parse(&format!("{ROTA}\n[settings.author]\nunpushed_wait = 1\n")).is_err());
    assert_eq!(
        w.settings[&(Scope::Global, None, "remind_after".into())].value,
        Value::Number(5)
    );
    assert_eq!(
        w.settings[&(Scope::Global, Some(Role::Reviewer), "permission".into())].value,
        Value::Text("plan".into())
    );
}

fn a_persons_runtime_or_model_set_before_is_named_as_replaced() {
    let set = |scope: Scope, key: &str| Event::SettingSet {
        scope,
        role: Some(Role::Refiner),
        key: key.into(),
        value: Value::Text("opus".into()),
        by: temet_work_core::command::PERSON.into(),
    };
    let (w, _) = world().replay_onto(&[
        set(Scope::Project(ProjectId::new("rota")), "model.claude"),
        set(
            Scope::Task(temet_work_core::ids::IssueId::new("rota", "12")),
            "model.claude",
        ),
    ]);
    assert_eq!(
        replaced(&w),
        ["model.claude = opus at rota for refiners, set by person"]
    );
}

/// A part that offers runners and names no default one, so a world with no
/// global runner cannot start.
struct Runners;

impl temet_work_core::Part for Runners {
    fn id(&self) -> &'static str {
        "runners"
    }
    fn choices(&self) -> Vec<settings::Choice> {
        vec![settings::Choice {
            key: "runner".into(),
            allowed: vec!["clacks".into()],
            default: None,
            takes: Default::default(),
            accounts: Vec::new(),
            resumes: Vec::new(),
        }]
    }
}

fn host() -> Host {
    Host::new(world(), vec![Box::new(Runners)])
}

const RUNNER: &str = "\n[settings]\nrunner = \"clacks\"\n";

/// The start's and a save's path: [`prepare`], then [`Prepared::apply`].
fn apply(host: &mut Host, path: &Path, text: &str, now_ms: u64) -> Result<(), String> {
    prepare(host.world(), path, text)?.apply(host, path, now_ms)
}

fn apply_sets_the_daemon_host_and_a_file_without_one_takes_it_away() {
    let path = Path::new("config.toml");
    let mut host = host();
    let text = format!("daemon_host = \"omit\"\n{ROTA}{RUNNER}");
    apply(&mut host, path, &text, 0).expect("applied");
    assert_eq!(host.world().daemon_host.as_deref(), Some("omit"));
    apply(&mut host, path, &format!("{ROTA}{RUNNER}"), 0).expect("applied");
    assert_eq!(host.world().daemon_host, None);
}

/// [`ROTA`] with a second agent on codex, a checkout on quirm and `more`.
fn routed(more: &str) -> String {
    let checkout = "\n[[project.checkout]]\nmachine = \"quirm\"\npath = \"/srv/rota\"\n";
    let rota = ROTA.replacen("\n[[agent]]", &format!("{checkout}\n[[agent]]"), 1);
    format!(
        "{rota}\n[[agent]]\nid = \"second\"\nruntime = \"codex\"\nmodel = \"gpt-5-codex\"\n\
         effort = \"medium\"\nescalate_to = \"deep\"\n{more}"
    )
}

fn routes_reach_the_listing_with_their_ladders_and_a_save_changes_them() {
    let plain = Config::parse(&routed("")).expect("parsed");
    let bytes = serde_json::to_string(&plain.listing(&world())).expect("json");
    assert!(
        !bytes.contains("routes") && !bytes.contains("runtimes"),
        "{bytes}"
    );
    let path = Path::new("config.toml");
    let mut host = host();
    let text = routed(
        "[[machine]]\nid = 'quirm'\nruntimes = ['codex']\n\
         [[route]]\nid = 'reviews'\npriority = 2\nroles = ['reviewer']\nprojects = ['rota']\n\
         machines = ['local']\nuse = ['second']\n[[route]]\nid = 'rest'\nuse = ['deep', 'second']\n",
    );
    apply(&mut host, path, &format!("{text}{RUNNER}"), 0).expect("applied");
    let here = host.world().here().clone();
    let listed = host.world().listings[&here].clone();
    let ids: Vec<_> = listed.routes.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["reviews", "rest"]);
    let reviews = &listed.routes[0];
    assert_eq!(
        (reviews.priority, &reviews.machines),
        (2, &vec![here.clone()])
    );
    let ladder: Vec<_> = reviews.ladders().map(|a| a.id.as_str()).collect();
    assert_eq!(ladder, ["second", "deep"]);
    assert_eq!(
        listed.limits[&MachineId::new("quirm")].runtimes,
        Some(vec!["codex".into()])
    );
    let bad = text.replace("use = ['second']", "use = ['nobody']");
    assert!(apply(&mut host, path, &format!("{bad}{RUNNER}"), 1).is_err());
    assert_eq!(host.world().listings[&here], listed, "the last file stays");
    apply(&mut host, path, &format!("{}{RUNNER}", routed("")), 2).expect("applied");
    assert!(host.world().listings[&here].routes.is_empty());
}

fn a_route_that_cannot_be_followed_is_refused_naming_it() {
    let route = |id: &str, more: &str| format!("[[route]]\nid = '{id}'\n{more}\n");
    let use_deep = "use = ['deep']";
    for (more, why) in [
        (route("a", ""), "[[route]] a has no use"),
        (route("a", "use = []"), "[[route]] a use is empty"),
        (
            route("a", "use = ['deep', 'deep']"),
            "use lists a name twice: deep",
        ),
        (
            route("a", "use = ['nobody']"),
            "route a names an agent that the file does not list: nobody",
        ),
        (
            route("a", "roles = []\nuse = ['deep']"),
            "[[route]] a roles is empty; leave it out to match everything",
        ),
        (
            route("a", "roles = ['king']\nuse = ['deep']"),
            "[[route]] a roles names no such role: ",
        ),
        (
            route("a", "projects = ['post']\nuse = ['deep']"),
            "route a names a project that the file does not list: post",
        ),
        (
            route("a", "areas = ['guild']\nuse = ['deep']"),
            "route a names an area that the file does not list: guild",
        ),
        (
            route("a", "machines = ['genua']\nuse = ['deep']"),
            "route a names a machine with no checkout in the file: genua; a machine is local, quirm",
        ),
        (
            route(
                "a",
                "roles = ['author']\nreviewers = ['angua']\nuse = ['deep']",
            ),
            "so its roles can only be reviewer",
        ),
        (
            route(
                "a",
                "roles = ['author', 'schedule']\nuse = ['deep', 'second']",
            ),
            "[[route]] a is for schedule, which runs one agent",
        ),
        (
            route(
                "a",
                "roles = ['summary']\nstages = ['plan']\nuse = ['deep']",
            ),
            "[[route]] a is for summary, which has no stage",
        ),
        (
            route("a", "priority = 'high'\nuse = ['deep']"),
            "[[route]] a priority takes a whole number",
        ),
        (
            route("a", "model = 'opus'\nuse = ['deep']"),
            "[[route]] a: ",
        ),
        (
            format!("{}{}", route("a", use_deep), route("a", use_deep)),
            "[[route]] a is listed twice",
        ),
        (
            format!(
                "{}{}",
                route("a", "roles = ['author', 'reviewer']\nuse = ['deep']"),
                route("b", "projects = ['rota']\nuse = ['second']")
            ),
            "routes a and b can both match the same start, and both have priority 0",
        ),
        (
            format!(
                "[[machine]]\nid = 'quirm'\nruntimes = ['codex']\n{}",
                route("a", "machines = ['quirm']\nuse = ['deep']")
            ),
            "runtimes in their [[machine]]: deep runs claude on quirm",
        ),
    ] {
        let e = Config::parse(&routed(&more)).expect_err(&more);
        assert!(e.contains(why), "{more}: {e}");
    }
    let apart = format!(
        "{}{}",
        route("a", "roles = ['author']\nuse = ['deep']"),
        route("b", "roles = ['reviewer', 'schedule']\nuse = ['second']")
    ) + &route("c", "roles = ['summary']\nuse = ['second']");
    Config::parse(&routed(&apart)).expect("no start matches both");
    let built = |more: &str| {
        let config = Config::parse(&routed(more)).expect("parsed");
        config.build_refused(&runtimes()).join("; ")
    };
    let gone = built("[[machine]]\nid = 'local'\nruntimes = ['golem']\n");
    assert!(
        gone.contains("local runtimes names golem, which is not in this build"),
        "{gone}"
    );
    for (from, to, why) in [
        (
            "gpt-5-codex",
            "opus",
            "agent second: opus is not a model codex takes",
        ),
        ("effort = \"medium\"", "effort = \"max\"", "agent second: "),
    ] {
        let text = routed(&route("a", "use = ['second']")).replace(from, to);
        let path = Path::new("config.toml");
        let e = prepare(&runtimes(), path, &text).expect_err(to);
        assert!(e.contains(why), "{e}");
    }
    let permission = built(&format!(
        "{}[settings.author]\npermission = 'acceptEdits'\n",
        route("a", use_deep)
    ));
    assert!(
        permission.contains("route a lets authors run agent deep"),
        "{permission}"
    );
    let writers = Config::parse(&routed(&route(
        "a",
        "roles = ['summary']\nuse = ['second']",
    )));
    let mut world = runtimes();
    assert!(writers.as_ref().unwrap().build_refused(&world).is_empty());
    world.small_models = [("claude".to_string(), "haiku".to_string())].into();
    assert_eq!(
        writers.unwrap().build_refused(&world),
        ["route a gives summaries to agent second, but codex writes no summaries"]
    );
    let permission = built(&format!(
        "{}[settings]\npermission = 'acceptEdits'\n",
        route("a", "roles = ['schedule']\nuse = ['deep']")
    ));
    assert!(
        permission.contains("route a lets schedules run agent deep"),
        "{permission}"
    );
}

fn a_machines_disk_free_min_reaches_the_world_and_a_save_without_it_takes_it_away() {
    let path = Path::new("config.toml");
    let mut host = host();
    let text = format!(
        "{ROTA}{RUNNER}\n[[machine]]\nid = \"local\"\ndisk_free_min = 20\n\n\
         [[machine]]\nid = \"local-spare\"\n"
    );
    let why = apply(&mut host, path, &text, 0).expect_err("refused");
    assert!(
        why.contains("[[machine]] local-spare: no checkout is on a machine of that name; a [[machine]] is local"),
        "{why}"
    );
    for (keys, free_min, free_stop) in [
        ("disk_free_min = 50\n", 50, 20),
        ("disk_free_min = 50\ndisk_free_stop = 30\n", 50, 30),
        ("disk_free_min = 12\n", 12, 12),
    ] {
        let text = format!("{ROTA}{RUNNER}\n[[machine]]\nid = \"local\"\n{keys}");
        apply(&mut host, path, &text, 0).expect("applied");
        let limits = Disk {
            free_min,
            free_stop,
        };
        let expected = BTreeMap::from([(MachineId::new(LOCAL), limits)]);
        assert_eq!(host.world().disk_limits, expected, "{keys}");
        let loaded = World::from_loaded(host.world().objects(), BTreeMap::new());
        assert_eq!(loaded.disk_limits, expected, "{keys}, loaded again");
    }
    apply(&mut host, path, &format!("{ROTA}{RUNNER}"), 0).expect("applied");
    assert!(host.world().disk_limits.is_empty());
}

fn a_machines_slots_are_logged_first_and_a_save_without_them_takes_them_away() {
    let path = Path::new("config.toml");
    let mut host = host();
    let checkout = "\n[[project.checkout]]\nmachine = \"mac\"\npath = \"/Users/vimes/src/rota\"\n";
    let rota = ROTA.replacen("\n[[agent]]", &format!("{checkout}\n[[agent]]"), 1);
    let machines = "\n[[machine]]\nid = 'local'\nslots = 3\n\n[[machine]]\nid = 'mac'\nsessions = 1\ncommands = 2\naccept = ['rota']\ndisk_free_min = 50\n";
    let text = format!("{rota}{RUNNER}{machines}");
    let parsed = Config::parse(&text).expect("parsed");
    let remote = Limits {
        sessions: Some(1),
        commands: Some(2),
        accept: Some(vec![ProjectId::new("rota")]),
        disk_free_min: Some(50),
        disk_free_stop: None,
        runtimes: None,
    };
    let events = parsed.events(host.world());
    assert_eq!(
        events[..2],
        [
            Event::MachineSet {
                machine: MachineId::new(LOCAL),
                limits: Limits::sessions(Some(3))
            },
            Event::MachineSet {
                machine: MachineId::new("mac"),
                limits: remote.clone()
            },
        ]
    );
    let normalized = format!(
        "{ROTA}{RUNNER}{machines}\n[[machine.checkout]]\nproject='rota'\npath='/Users/vimes/src/rota'\n"
    );
    assert_eq!(Config::parse(&normalized).unwrap(), parsed);
    assert!(Config::parse(&normalized.replace(ROTA, &rota)).is_err());
    let local=ROTA.replace("path = \"/home/vimes/src/rota\"\nauthors = 2","[[machine]]\nid='local'\n[[machine.checkout]]\nproject='rota'\nfolders_in='/home/vimes/src'\nauthors=2");
    let local = Config::parse(&local).unwrap();
    assert!(local.projects[0].clones);
    assert_eq!(local.projects[0].path, "/home/vimes/src/rota");
    assert_eq!(local.projects[0].authors, Authors::Worktrees(2));
    apply(&mut host, path, &text, 0).unwrap();
    assert_eq!(host.world().slots[&MachineId::new("mac")], remote);
    assert_eq!(host.world().slots[&MachineId::new(LOCAL)].sessions, Some(3));
    assert!(
        !parsed
            .events(host.world())
            .iter()
            .any(|e| matches!(e, Event::MachineSet { .. }))
    );
    let fewer = format!("{rota}{RUNNER}\n[[machine]]\nid='local'\nsessions=3\n");
    assert_eq!(
        Config::parse(&fewer).unwrap().events(host.world())[0],
        Event::MachineSet {
            machine: MachineId::new("mac"),
            limits: Limits::default()
        }
    );
    apply(&mut host, path, &fewer, 0).unwrap();
    assert_eq!(host.world().slots.len(), 1);
    assert!(host.world().disk_limits.is_empty());
    for invalid in [
        "sessions=0",
        "commands=0",
        "slots=2\nsessions=3",
        "accept=['ghost']",
        "accept=['rota','rota']",
        "[[machine.checkout]]\nproject='ghost'\npath='/srv/watch'",
    ] {
        assert!(
            Config::parse(&format!("{ROTA}\n[[machine]]\nid='local'\n{invalid}")).is_err(),
            "{invalid}"
        );
    }
}

fn a_machine_table_takes_a_checkouts_machine_and_refuses_a_twin_an_unknown_key_and_zero() {
    let checkout = "\n[[project.checkout]]\nmachine = \"mac\"\npath = \"/Users/vimes/src/rota\"\n";
    let rota = ROTA.replacen("\n[[agent]]", &format!("{checkout}\n[[agent]]"), 1);
    let parsed = Config::parse(&format!(
        "{rota}\n[[machine]]\nid = \"mac\"\ndisk_free_min = 50\n\n[[machine]]\nid = \"local\"\n"
    ))
    .expect("parsed");
    assert_eq!(
        parsed.machines,
        vec![
            MachineConf {
                id: "mac".into(),
                limits: Limits {
                    disk_free_min: Some(50),
                    ..Default::default()
                },
            },
            MachineConf {
                id: "local".into(),
                limits: Limits::default(),
            },
        ]
    );
    assert_eq!(
        parsed.disk_limits(&MachineId::new(LOCAL)),
        BTreeMap::from([(MachineId::new("mac"), Disk::new(50, None))]),
        "no limit for local"
    );
    for (machines, refusal) in [
        (
            "[[machine]]\nid = \"mac\"\n[[machine]]\nid = \"mac\"\n",
            "[[machine]] mac is listed twice",
        ),
        (
            "[[machine]]\nid = \"mac\"\nfree_min = 5\n",
            "[[machine]] mac: [machine] free_min",
        ),
        (
            "[[machine]]\nid = \"mac\"\ndisk_free_min = 0\n",
            "[[machine]] mac disk_free_min is at least 1 gigabyte",
        ),
        (
            "[[machine]]\nid = \"mac\"\ndisk_free_min = \"lots\"\n",
            "[[machine]] mac disk_free_min takes a whole number",
        ),
        (
            "[[machine]]\nid = \"mac\"\ndisk_free_min = 50\ndisk_free_stop = 60\n",
            "[[machine]] mac disk_free_stop of 60 is above its disk_free_min of 50",
        ),
        (
            "[[machine]]\nid = \"mac\"\ndisk_free_min = 50\ndisk_free_stop = 0\n",
            "[[machine]] mac disk_free_stop is at least 1 gigabyte",
        ),
        (
            "[[machine]]\nid = \"mac\"\ndisk_free_stop = 10\n",
            "[[machine]] mac disk_free_stop needs a disk_free_min beside it",
        ),
        (
            "[[machine]]\nid = \"mac\"\nslots = 0\n",
            "[[machine]] mac slots is at least 1; leave it out for no limit",
        ),
        (
            "[[machine]]\nid = \"mac\"\nslots = 2.5\n",
            "[[machine]] mac slots takes a whole number",
        ),
        (
            "[[machine]]\nid = \"mac\"\nslots = -1\n",
            "[[machine]] mac slots takes a whole number",
        ),
        (
            "[[machine]]\nid = \"lancre\"\nslots = 2\n",
            "[[machine]] lancre: no checkout is on a machine of that name; a [[machine]] is local, mac",
        ),
    ] {
        let why = Config::parse(&format!("{rota}\n{machines}")).expect_err(refusal);
        assert!(why.contains(refusal), "{why}");
    }
}

fn apply_refuses_an_old_file_or_a_key_it_does_not_know_and_changes_nothing() {
    let path = Path::new("config.toml");
    let mut host = host();
    apply(&mut host, path, &format!("{ROTA}{RUNNER}"), 0).expect("applied");
    let applied = host.world().applied;
    for text in [
        format!("night_shift = true\n{ROTA}{RUNNER}"),
        format!("{OLD}{RUNNER}"),
    ] {
        let why = apply(&mut host, path, &text, 0).expect_err("refused");
        assert!(why.starts_with("config.toml: "), "{why}");
        assert_eq!(host.world().applied, applied);
    }
}

fn apply_refuses_a_file_that_leaves_the_build_unable_to_start_and_applies_none_of_it() {
    let path = Path::new("config.toml");
    let mut host = host();
    apply(&mut host, path, &format!("{ROTA}{RUNNER}"), 0).expect("applied");
    let applied = host.world().applied;
    let why = apply(&mut host, path, ROTA, 0).expect_err("refused");
    assert!(why.contains("no default runner"), "{why}");
    assert_eq!(host.world().applied, applied, "none of its events");
}

fn a_folder_of_an_older_log_the_file_no_longer_lists_leaves_once_its_issue_finishes() {
    let (mut w, _) = world().replay_onto(&Config::parse(ROTA).expect("parse").events(&world()));
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("rota-1"),
        project: ProjectId::new("rota"),
        machine: MachineId::new(LOCAL),
        path: "/srv/rota-1".into(),
        kind: FolderKind::Clone,
    });
    if let Some(f) = w.folders.get_mut(&FolderId::new("rota-1")) {
        f.holder = Some(temet_work_core::ids::IssueId::new("rota", "12"));
    }
    let events = Config::parse(ROTA).expect("parse").events(&w);
    assert_eq!(
        events,
        [Event::FolderRemoved {
            folder: FolderId::new("rota-1")
        }]
    );
    let (w, _) = w.replay_onto(&events);
    let f = &w.folders[&FolderId::new("rota-1")];
    assert!(f.leaving && f.holder.is_some(), "it stays while held");
}

fn a_project_id_that_is_not_a_plain_name_is_refused_as_its_worktrees_folder_would_leave_the_root() {
    for id in [
        "../ankh",
        "/srv/ankh",
        "ankh/watch",
        ".ankh",
        "..",
        "ankh morpork",
        "ankh#12",
        "",
    ] {
        let text = format!(
            "[[project]]\nid = \"{id}\"\nrepo = \"github:ankh-morpork/watch\"\n\
             path = \"/srv/vimes/watch\"\nauthors = 2\n"
        );
        let why = Config::parse(&text).expect_err(id);
        assert!(
            why.contains("is not a plain name") || why.contains("takes a word"),
            "{id}: {why}"
        );
    }
    for id in ["ankh", "ankh-morpork_2.0", "7th-watch"] {
        let text = format!(
            "[[project]]\nid = \"{id}\"\nrepo = \"github:ankh-morpork/watch\"\n\
             path = \"/srv/vimes/watch\"\nauthors = 2\n"
        );
        let config = Config::parse(&text).expect(id);
        for f in config.folders(Path::new("/srv/worktrees")) {
            assert!(
                Path::new(&f.path).parent() == Some(&Path::new("/srv/worktrees").join(id)),
                "{id}: {}",
                f.path
            );
        }
    }
}

/// ROTA with its agent deep escalating to `to`, and `more` agents after it.
fn escalating(to: &str, more: &str) -> String {
    ROTA.replace(
        "effort = \"high\"\n",
        &format!("effort = \"high\"\nescalate_to = \"{to}\"\n{more}"),
    )
}

const WIDE: &str =
    "\n[[agent]]\nid = \"wide\"\nruntime = \"codex\"\nmodel = \"gpt-5-codex\"\neffort = \"high\"\n";

fn an_agents_escalate_to_reaches_each_role_it_runs_with_the_ladder_behind_it() {
    let w = world_of(&escalating("wide", WIDE));
    let g = &w.groups[&GroupId::new("watch")];
    let author = &g.agents[&Role::Author];
    let wide = author.escalate_to.as_deref().expect("deep escalates");
    assert_eq!(
        (
            wide.id.as_str(),
            wide.runtime.as_str(),
            wide.escalate_to.is_none()
        ),
        ("wide", "codex", true)
    );
    let none = Config::parse(ROTA).expect("parse");
    assert!(
        none.events(&w)
            .iter()
            .any(|e| matches!(e, Event::GroupCreated { .. })),
        "{:?}",
        none.events(&w)
    );
}

fn an_escalate_to_that_names_no_agent_or_comes_back_on_itself_is_refused() {
    let unknown = Config::parse(&escalating("vetinari", "")).expect_err("unknown");
    assert_eq!(
        unknown,
        "agent deep escalates to agent vetinari, which is not listed"
    );
    let own = Config::parse(&escalating("deep", "")).expect_err("itself");
    assert!(
        own.contains("agent deep's escalate_to comes back to agent deep"),
        "{own}"
    );
    let round = Config::parse(&escalating(
        "wide",
        &WIDE.replace(
            "effort = \"high\"\n",
            "effort = \"high\"\nescalate_to = \"deep\"\n",
        ),
    ))
    .expect_err("a loop");
    assert!(
        round.contains("deep -> wide -> deep; a ladder ends"),
        "{round}"
    );
}

fn an_agent_on_a_ladder_is_held_to_its_runtime_and_the_effort_cap_to_an_effort_a_runtime_takes() {
    let mut world = runtimes();
    if let Some(gemini) = world
        .catalog
        .get_mut("runtime")
        .and_then(|c| c.takes.get_mut("gemini"))
    {
        gemini.permissions = vec!["auto".into()];
    }
    let gemini = WIDE
        .replace("codex", "gemini")
        .replace("gpt-5-codex", "gemini-2.5-pro")
        .replace("effort = \"high\"\n", "");
    let text = format!(
        "{}\n[settings]\npermission = \"plan\"\n",
        escalating("wide", &gemini)
    );
    let why = Config::parse(&text)
        .expect("parse")
        .check_build(&world)
        .expect_err("refused");
    assert!(
        why.contains("run agent wide: permission plan is not one gemini takes"),
        "{why}"
    );
    assert!(!why.contains("claude"), "{why}");
    let cap = |value: &str| format!("{ROTA}\n[settings]\neffort_cap = \"{value}\"\n");
    let why = Config::parse(&cap("hihg"))
        .expect("parse")
        .check_build(&world)
        .expect_err("refused");
    assert!(
        why.contains("effort_cap \"hihg\" is no effort a runtime of this build takes"),
        "{why}"
    );
    for taken in ["xhigh", "minimal"] {
        Config::parse(&cap(taken))
            .expect("parse")
            .check_build(&world)
            .expect(taken);
    }
}

/// [`ROTA`] with the accounts `work` and `home` of Claude Code and `night` of
/// Codex, and `extra` after them.
fn with_accounts(extra: &str) -> String {
    format!(
        "{ROTA}\n[[account]]\nid = \"work\"\nruntime = \"claude\"\nfolder = \"/home/vimes/.claude-work\"\n\n\
         [[account]]\nid = \"home\"\nruntime = \"claude\"\nfolder = \"/home/vimes/.claude-home\"\n\n\
         [[account]]\nid = \"night\"\nruntime = \"codex\"\nfolder = \"/home/vimes/.codex-night\"\n{extra}"
    )
}

/// [`runtimes`], with Claude Code and Codex taking accounts, as the harness
/// part says.
fn taking_accounts() -> World {
    let mut w = runtimes();
    w.catalog.get_mut("runtime").expect("runtimes").accounts =
        vec!["claude".into(), "codex".into()];
    w
}

fn accounts_are_read_on_this_machine_by_default_and_become_events_once() {
    let config = Config::parse(&with_accounts("")).expect("parsed");
    assert_eq!(
        config.accounts[0],
        AccountConf {
            id: "work".into(),
            runtime: "claude".into(),
            machine: "local".into(),
            folder: "/home/vimes/.claude-work".into(),
        }
    );
    let world = world_of(&with_accounts(""));
    assert_eq!(
        world.account_folders.keys().collect::<Vec<_>>(),
        ["home", "night", "work"]
    );
    let fewer = Config::parse(
        &with_accounts("").replace("/home/vimes/.claude-home", "/home/vimes/.claude-second"),
    )
    .expect("parsed");
    let fewer = Config {
        accounts: fewer
            .accounts
            .into_iter()
            .filter(|a| a.id != "night")
            .collect(),
        ..fewer
    };
    assert_eq!(
        fewer.events(&world)[..2],
        [
            Event::AccountRemoved {
                account: "night".into()
            },
            Event::AccountSet {
                account: "home".into(),
                runtime: "claude".into(),
                machine: MachineId::new(LOCAL),
                folder: "/home/vimes/.claude-second".into(),
            },
        ]
    );
}

fn an_account_is_refused_for_a_relative_folder_a_shared_folder_a_twin_or_an_unknown_machine() {
    let refused = |extra: &str, said: &str| {
        let why = Config::parse(&with_accounts(extra)).expect_err(said);
        assert!(why.contains(said), "{why}");
    };
    refused(
        "\n[[account]]\nid = \"spare\"\nruntime = \"claude\"\nfolder = \".claude-spare\"\n",
        "folder is a whole path",
    );
    refused(
        "\n[[account]]\nid = \"spare\"\nruntime = \"claude\"\nfolder = \"/home/vimes/.claude-work/\"\n",
        "account work has the folder /home/vimes/.claude-work/ on local already",
    );
    refused(
        "\n[[account]]\nid = \"work\"\nruntime = \"claude\"\nfolder = \"/home/vimes/.other\"\n",
        "[[account]] work is listed twice",
    );
    refused(
        "\n[[account]]\nid = \"spare\"\nruntime = \"claude\"\nmachine = \"lancre\"\nfolder = \"/x\"\n",
        "no checkout is on machine lancre",
    );
    refused(
        "\n[[account]]\nid = \"spare\"\nruntime = \"claude\"\nfolder = \"/x\"\ntoken = \"t\"\n",
        "token",
    );
}

fn an_account_of_a_runtime_that_takes_none_or_a_setting_naming_an_undeclared_one_is_refused() {
    let world = taking_accounts();
    let gemini = Config::parse(&with_accounts(
        "\n[[account]]\nid = \"lamp\"\nruntime = \"gemini\"\nfolder = \"/home/vimes/.gemini\"\n",
    ))
    .expect("parsed");
    assert_eq!(
        gemini.build_refused(&world),
        [
            "[[account]] lamp: runtime gemini takes no account; the runtimes that take one are claude, codex"
        ]
    );
    let listed = |settings: &str| {
        Config::parse(&with_accounts(&format!("\n[settings]\n{settings}\n")))
            .expect("parsed")
            .build_refused(&world)
    };
    assert_eq!(
        listed("account = [\"home\", \"night\"]"),
        Vec::<String>::new()
    );
    assert_eq!(listed("account = \"work\""), Vec::<String>::new());
    let undeclared = listed("account = [\"work\", \"day\"]");
    assert!(
        undeclared[0].contains("names account day, which the machine file does not declare"),
        "{undeclared:?}"
    );
    let other = listed("\"account.codex\" = [\"work\"]");
    assert!(
        other[0].contains("names account work, which is an account of claude, not codex"),
        "{other:?}"
    );
}

fn an_account_list_is_kept_as_one_value_with_commas() {
    let world = world_of(&with_accounts(
        "\n[settings]\naccount = [\"home\", \"work\"]\n",
    ));
    assert_eq!(
        world.settings[&(Scope::Global, None, "account".to_string())]
            .value
            .to_string(),
        "home, work"
    );
}

fn an_unquoted_runtimes_list_reads_as_that_runtimes_account_setting() {
    let world = world_of(&with_accounts(
        "\n[settings]\naccount.codex = [\"night\"]\n\n[settings.reviewer]\naccount.claude = [\"home\"]\n",
    ));
    assert_eq!(
        world.settings[&(Scope::Global, None, "account.codex".to_string())]
            .value
            .to_string(),
        "night"
    );
    assert_eq!(
        world.settings[&(
            Scope::Global,
            Some(Role::Reviewer),
            "account.claude".to_string()
        )]
            .value
            .to_string(),
        "home"
    );
}

/// [`ROTA`] with the variant `lamp`: a piece for each place, and `extra` after
/// it.
fn with_variants(extra: &str) -> String {
    format!(
        "{ROTA}\n[[variant]]\nid = \"lamp\"\n\n\
         [[variant.piece]]\nin = \"config\"\npath = \"rules/vimes.md\"\ndo = \"withhold\"\n\n\
         [[variant.piece]]\nin = \"work\"\npath = \"AGENTS.md\"\ndo = \"replace\"\ntext = \"Marker sentence.\"\n\n\
         [[variant.piece]]\nin = \"brief\"\npath = \"project:rota\"\ndo = \"add\"\ntext = \"Mind the dragons.\"\n{extra}"
    )
}

fn variants_are_read_with_their_pieces_and_become_events_once() {
    let config = Config::parse(&with_variants("")).expect("parsed");
    let [lamp] = config.variants.as_slice() else {
        panic!("{:?}", config.variants);
    };
    assert_eq!(lamp.id, "lamp");
    assert_eq!(lamp.pieces.len(), 3);
    assert_eq!(lamp.pieces[1].text.as_deref(), Some("Marker sentence."));
    let world = world_of(&with_variants(""));
    assert_eq!(world.variants.keys().collect::<Vec<_>>(), ["lamp"]);

    let none = Config::parse(ROTA).expect("parsed");
    assert_eq!(
        none.events(&world)[..1],
        [Event::VariantRemoved { id: "lamp".into() }]
    );
}

fn a_variants_text_may_come_from_a_file_read_each_time() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/tw-test")
        .join(format!("variant-from-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("folder");
    let file = dir.join("vimes.md");
    std::fs::write(&file, "Sam Vimes' rules").expect("file");
    let toml = |from: &str| {
        format!(
            "{ROTA}\n[[variant]]\nid = \"lamp\"\n\n[[variant.piece]]\nin = \"config\"\n\
             path = \"rules/vimes.md\"\ndo = \"replace\"\nfrom = \"{from}\"\n"
        )
    };
    let config = Config::parse(&toml(&file.to_string_lossy())).expect("parsed");
    assert_eq!(
        config.variants[0].pieces[0].text.as_deref(),
        Some("Sam Vimes' rules")
    );
    let why = Config::parse(&toml("rules.md")).expect_err("relative");
    assert!(why.contains("from is a whole path"), "{why}");
    let why = Config::parse(&toml("/no/such/file.md")).expect_err("missing");
    assert!(
        why.contains("variant lamp") || why.contains("[[variant]] lamp"),
        "{why}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn a_config_piece_under_a_session_folder_is_refused() {
    let refused = |piece: &str, said: &[&str]| {
        let why = Config::parse(&with_variants(piece)).expect_err(piece);
        for s in said {
            assert!(why.contains(s), "{why}");
        }
    };
    refused(
        "\n[[variant.piece]]\nin = \"config\"\npath = \"projects/k/memory/MEMORY.md\"\ndo = \"add\"\ntext = \"x\"\n",
        &["variant lamp", "piece 4", "session folder", "transcripts"],
    );
    refused(
        "\n[[variant.piece]]\nin = \"config\"\npath = \"sessions/x\"\ndo = \"withhold\"\n",
        &["variant lamp", "sessions"],
    );
    Config::parse(&with_variants(
        "\n[[variant.piece]]\nin = \"work\"\npath = \"projects/x\"\ndo = \"add\"\ntext = \"x\"\n",
    ))
    .expect("accepted");
}

fn a_variant_piece_that_cannot_be_run_is_refused_when_the_file_is_read() {
    let refused = |piece: &str, said: &str| {
        let why = Config::parse(&with_variants(piece)).expect_err(said);
        assert!(why.contains(said), "{why}");
    };
    refused(
        "\n[[variant.piece]]\nin = \"config\"\npath = \".credentials.json\"\ndo = \"withhold\"\n",
        "sign-in",
    );
    refused(
        "\n[[variant.piece]]\nin = \"config\"\npath = \"auth.json\"\ndo = \"replace\"\ntext = \"x\"\n",
        "sign-in",
    );
    refused(
        "\n[[variant.piece]]\nin = \"brief\"\npath = \"stop\"\ndo = \"withhold\"\n",
        "STOP",
    );
    refused(
        "\n[[variant.piece]]\nin = \"brief\"\npath = \"tea\"\ndo = \"withhold\"\n",
        "not a passage",
    );
    refused(
        "\n[[variant.piece]]\nin = \"config\"\npath = \"../x\"\ndo = \"add\"\ntext = \"x\"\n",
        "..",
    );
    refused(
        "\n[[variant.piece]]\nin = \"config\"\npath = \"x\"\ndo = \"add\"\ntext = \"a\"\nfrom = \"/b\"\n",
        "text or from, not both",
    );
    refused(
        "\n[[variant.piece]]\nin = \"config\"\npath = \"x\"\ndo = \"add\"\n",
        "takes text",
    );
    refused(
        "\n[[variant.piece]]\nin = \"elsewhere\"\npath = \"x\"\ndo = \"add\"\ntext = \"x\"\n",
        "in is config, work or brief",
    );
    refused(
        "\n[[variant.piece]]\nin = \"config\"\npath = \"x\"\ndo = \"add\"\ntext = \"x\"\nmode = \"1\"\n",
        "mode",
    );
    let big = "x".repeat(100 * 1024 + 1);
    refused(
        &format!(
            "\n[[variant.piece]]\nin = \"config\"\npath = \"x\"\ndo = \"add\"\ntext = \"{big}\"\n"
        ),
        "variant lamp",
    );
    refused(
        "\n[[variant]]\nid = \"lamp\"\n",
        "[[variant]] lamp is listed twice",
    );
}

fn a_setting_naming_an_undeclared_variant_is_refused() {
    let world = runtimes();
    let listed = |settings: &str| {
        Config::parse(&format!("{}\n[settings]\n{settings}\n", with_variants("")))
            .expect("parsed")
            .build_refused(&world)
    };
    assert_eq!(listed("variant = \"lamp\""), Vec::<String>::new());
    let refused = listed("variant = \"torch\"");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].contains("variant torch") && refused[0].contains("lamp"),
        "{refused:?}"
    );
}

fn config_commands_make_the_events_of_the_matching_file_save() {
    use temet_work_core::machine::MachineChange as C;
    const BASE: &str = r#"
[[project]]
id = "rota"
repo = "github:ankh-morpork/rota"
path = "/home/vimes/src/rota"
authors = 2

[[project]]
id = "clacks"
repo = "github:ankh-morpork/clacks"
path = "/home/vimes/src/clacks"

[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"

[[agent]]
id = "spare"
runtime = "claude"
model = "sonnet"
effort = "low"

[[group]]
id = "watch"
projects = ["rota", "clacks"]
milestones = ["Clocks"]
does = ["refine", "author"]
agent = "deep"
"#;
    let path = Path::new("config.toml");
    let mut host = Host::new(runtimes(), Vec::new());
    apply(&mut host, path, BASE, 0).expect("the base file applies");
    let words = |w: &[&str]| w.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    let mine = |kind: &str, verb: &str, id: &str, w: &[&str]| {
        C::parse(kind, verb, id, &words(w)).expect("parses")
    };
    let without_clacks = BASE
        .replace(
            "[[project]]\nid = \"clacks\"\nrepo = \"github:ankh-morpork/clacks\"\npath = \"/home/vimes/src/clacks\"\n\n",
            "",
        )
        .replace("[\"rota\", \"clacks\"]", "[\"rota\"]");
    let cases: Vec<(C, String)> = vec![
        (mine("project", "remove", "clacks", &[]), without_clacks),
        (
            mine("project", "set", "rota", &["authors=main", "path=/srv/rota"]),
            BASE.replace("authors = 2", "authors = \"main\"")
                .replace("/home/vimes/src/rota", "/srv/rota"),
        ),
        (
            mine(
                "group",
                "add",
                "night",
                &["projects=clacks", "milestones=Bells", "does=refine", "agent=spare"],
            ),
            format!(
                "{BASE}\n[[group]]\nid = \"night\"\nprojects = [\"clacks\"]\nmilestones = [\"Bells\"]\ndoes = [\"refine\"]\nagent = \"spare\"\n"
            ),
        ),
        (
            mine("group", "remove", "watch", &[]),
            BASE.split("[[group]]").next().expect("a head").to_string(),
        ),
        (
            mine(
                "group",
                "set",
                "watch",
                &["projects=rota", "milestones=", "agent=spare", "name=Night"],
            ),
            BASE.replace("[\"rota\", \"clacks\"]", "[\"rota\"]")
                .replace("milestones = [\"Clocks\"]\n", "milestones = []\n")
                .replace("agent = \"deep\"\n", "agent = \"spare\"\nname = \"Night\"\n"),
        ),
        (
            mine(
                "agent",
                "add",
                "third",
                &["runtime=claude", "model=opus", "effort=high"],
            ),
            format!(
                "{BASE}\n[[agent]]\nid = \"third\"\nruntime = \"claude\"\nmodel = \"opus\"\neffort = \"high\"\n"
            ),
        ),
        (
            mine("agent", "remove", "spare", &[]),
            BASE.replace(
                "[[agent]]\nid = \"spare\"\nruntime = \"claude\"\nmodel = \"sonnet\"\neffort = \"low\"\n\n",
                "",
            ),
        ),
        (
            mine("agent", "set", "spare", &["model=opus", "effort=high"]),
            BASE.replace("model = \"sonnet\"", "model = \"opus\"")
                .replace("effort = \"low\"", "effort = \"high\""),
        ),
    ];
    for (change, typed) in cases {
        let edited =
            crate::manage::edit(BASE, &change).unwrap_or_else(|e| panic!("{}: {e}", change.name()));
        let by_command = prepare(host.world(), path, &edited.text)
            .unwrap_or_else(|e| panic!("{}: {e}", change.name()));
        let by_hand = prepare(host.world(), path, &typed)
            .unwrap_or_else(|e| panic!("{} typed: {e}", change.name()));
        assert_eq!(
            by_command.events(),
            by_hand.events(),
            "{}: the file edited\n{}",
            change.name(),
            edited.text
        );
        assert!(
            !by_hand.events().is_empty() || change.name().starts_with("agent"),
            "{} changes the world",
            change.name()
        );
    }
}

fn only_a_changed_personal_schedule_is_published() {
    let file =
        format!("{ROTA}\n[[schedule]]\nproject='rota'\nname='bells'\nevery='hour'\nrun='ring'");
    let mut h = Host::new(world(), vec![]);
    let path = Path::new("config.toml");
    for (text, expected) in [
        (&file[..], 1),
        (&file, 0),
        (&file.replace("hour", "30m"), 1),
        (ROTA, 1),
        (ROTA, 0),
    ] {
        let prepared = prepare(h.world(), path, text).unwrap();
        assert_eq!(
            prepared
                .events()
                .iter()
                .filter(|e| matches!(e, Event::PersonalSchedulesSet { .. }))
                .count(),
            expected
        );
        prepared.apply(&mut h, path, 1).unwrap();
        assert_eq!(h.world().personal_schedules.is_empty(), text == ROTA);
    }
    for project in ["", "project='lancre'"] {
        let bad = file.replace("project='rota'", project);
        let why = prepare(h.world(), path, &bad).unwrap_err();
        assert!(
            why.contains("config.toml") && why.contains("project"),
            "{why}"
        );
    }
}
