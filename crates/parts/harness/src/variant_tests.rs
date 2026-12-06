//! A session that runs a corpus variant (#393): its programs name the variant's
//! config folder, the readers keep the login folder, the build runs first, and
//! a runtime that takes no corpus pieces fails the start naming the piece.

use super::*;
use temet_work_core::Event;
use temet_work_core::ids::{FolderId, GroupId, IssueId, MachineId, ProjectId};
use temet_work_core::launch::ResumeRun;
use temet_work_core::model::{AgentAccount, AgentState};
use temet_work_core::settings::{Scope, Value};
use temet_work_core::variants::VariantUsed;
use temet_work_core::world::LOCAL;

const WORK: &str = "/home/vimes/.hex-work";
const DEST_DIR: &str = "/srv/state/variants";
const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

/// A runtime that keeps its user files in the folder `HEX_HOME` names and reads its
/// sign-in where `HEX_LOGIN` says, when it has a [`HexCorpus`].
struct Hex;

impl Harness for Hex {
    fn id(&self) -> &'static str {
        "hex"
    }
    fn is_default(&self) -> bool {
        true
    }
    fn program(&self, brief: &Brief) -> Program {
        Program {
            argv: vec!["hex".into(), brief.task.clone()],
            env: vec![("HEX_HOME".into(), "/home/daemon/.hex".into())],
        }
    }
    fn trust_program(&self, folder: &Path) -> Option<Program> {
        Some(trust_folder_program(self.id(), folder))
    }
    fn account_var(&self) -> Option<String> {
        Some("HEX_HOME".into())
    }
    fn resume_program(&self, brief: &Brief, resume: &Resume) -> Option<Program> {
        let mut p = self.program(brief);
        p.argv = vec!["hex".into(), "resume".into(), resume.session_id.clone()];
        Some(p)
    }
    fn has_session_program(&self, folder: &Path, id: &str) -> Option<Program> {
        Some(has_session_program(self.id(), folder, id))
    }
}

fn config_piece() -> Piece {
    Piece {
        place: Place::Config,
        path: "CLAUDE.md".into(),
        action: Do::Add,
        text: Some("Always say please.".into()),
    }
}

/// ankh#1 with a folder, a plan and the account `work` when `account`, the
/// variant `lamp` named for every role, and a folder for variant folders.
fn world(part: &Harnesses, account: bool, pieces: Vec<Piece>) -> World {
    let mut w = World::default();
    for c in part.choices() {
        w.catalog.insert(c.key.clone(), c);
    }
    w.apply(&Event::IssueSynced {
        issue: IssueId::new("ankh", "1"),
        title: "issue 1".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        closed: false,
    });
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    w.apply(&Event::PlanWritten {
        issue: IssueId::new("ankh", "1"),
        plan: Default::default(),
    });
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("f1"),
        project: ProjectId::new("ankh"),
        machine: MachineId::new(LOCAL),
        path: "/work/a".into(),
        kind: Default::default(),
    });
    let set = |key: &str, value: &str| Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: key.into(),
        value: Value::Text(value.into()),
        by: "person".into(),
    };
    if account {
        w.apply(&Event::AccountSet {
            account: "work".into(),
            runtime: "hex".into(),
            machine: MachineId::new(LOCAL),
            folder: WORK.into(),
        });
        w.apply(&set("account", "work"));
    }
    w.apply(&Event::VariantSet {
        id: "lamp".into(),
        variant: Variant {
            id: "lamp".into(),
            pieces,
        },
    });
    w.apply(&set("variant", "lamp"));
    w.variant_folders = Some(DEST_DIR.into());
    w
}

fn start() -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: IssueId::new("ankh", "1"),
        folder: Some(FolderId::new("f1")),
    }
}

fn effect(part: &mut Harnesses, world: &World) -> Effect {
    let Outcome::Done { mut effects, .. } = part.carry_out(&start(), world, 0) else {
        panic!("not done");
    };
    assert_eq!(effects.len(), 1, "{effects:?}");
    effects.remove(0)
}

fn var<'a>(program: &'a Program, name: &str) -> Vec<&'a str> {
    program
        .env
        .iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .collect()
}

/// What a trust step run through `env VAR=DEST` is told: the arguments after
/// the shell wrapper's two folders.
fn then(before: &Program) -> &[String] {
    &before.argv[6..]
}

#[test]
fn run_puts_the_variant_folder_in_the_account_variable() {
    let mut part = Harnesses::default();
    part.add(Box::new(Hex));
    part.add_corpus(Box::new(HexCorpus));
    let mut world = world(&part, true, vec![config_piece()]);
    // A lost author that ran the same variant, whose session is resumed.
    let author = AgentId::new("author-1");
    world.apply(&Event::AgentStarted {
        agent: author.clone(),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(IssueId::new("ankh", "1")),
        machine: MachineId::new(LOCAL),
        folder: Some(FolderId::new("f1")),
        secret_digest: None,
        runtime: Some("hex".into()),
        model: None,
        session_id: Some(SESSION.into()),
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
    });
    world.apply(&Event::AgentAccount {
        agent: author.clone(),
        account: AgentAccount {
            name: "work".into(),
            folder: WORK.into(),
        },
    });
    let lamp = world.variants["lamp"].clone();
    world.apply(&Event::AgentVariant {
        agent: author.clone(),
        variant: VariantUsed::of(&lamp),
    });
    world.apply(&Event::AgentChanged {
        agent: author,
        state: AgentState::Ended,
        lost: true,
    });

    let Effect::Run {
        launch,
        program,
        before,
        resume,
        ..
    } = effect(&mut part, &world)
    else {
        panic!("not a run");
    };
    let dest = format!("{DEST_DIR}/{}", launch.agent.0);
    assert_eq!(launch.variant_folder.as_deref(), Some(Path::new(&dest)));

    // The start names the variant folder, and the login folder in the
    // variable the sign-in is read through.
    assert_eq!(var(&program, "HEX_HOME"), [dest.as_str()]);
    assert_eq!(var(&program, "HEX_LOGIN"), [WORK]);

    // The build comes first, then the trust step with the variant folder.
    let before = before.expect("the build and the trust step");
    assert_eq!(before.argv[..4], ["sh", "-c", BUILD_THEN, "sh"]);
    assert_eq!(before.argv[4..6], ["hex", dest.as_str()]);
    assert_eq!(
        then(&before)[..4],
        [
            "env",
            &format!("HEX_HOME={dest}"),
            "temet-work",
            "trust-folder"
        ]
    );
    // The build carries the login folder as its base, and never the variant
    // folder in the account variable.
    assert_eq!(var(&before, CORPUS_BASE_VAR), [WORK]);
    assert_eq!(var(&before, "HEX_HOME"), [WORK]);
    assert_eq!(var(&before, "HEX_LOGIN"), [WORK]);
    assert_eq!(var(&before, CORPUS_WORK_VAR), ["/work/a"]);
    let pieces: Vec<Piece> =
        serde_json::from_str(var(&before, VARIANT_VAR)[0]).expect("the pieces as JSON");
    assert_eq!(pieces, vec![config_piece()]);

    // A resume names the variant folder, and its check keeps the login folder.
    let resume = resume.expect("the lost session is resumed");
    let ResumeRun::Try { check, program, .. } = *resume else {
        panic!("not a try");
    };
    assert_eq!(var(&program, "HEX_HOME"), [dest.as_str()]);
    assert_eq!(var(&program, "HEX_LOGIN"), [WORK]);
    assert_eq!(var(&check, "HEX_HOME"), [WORK], "the transcripts are there");
    assert_eq!(var(&check, "HEX_LOGIN"), Vec::<&str>::new());
}

#[test]
fn without_an_account_the_login_folder_is_the_one_the_start_program_carries() {
    let mut part = Harnesses::default();
    part.add(Box::new(Hex));
    part.add_corpus(Box::new(HexCorpus));
    let world = world(&part, false, vec![config_piece()]);
    let Effect::Run {
        program, before, ..
    } = effect(&mut part, &world)
    else {
        panic!("not a run");
    };
    // The daemon's own value is the base, the login and the readings' folder.
    assert_eq!(var(&program, "HEX_LOGIN"), ["/home/daemon/.hex"]);
    let before = before.expect("built");
    assert_eq!(var(&before, CORPUS_BASE_VAR), ["/home/daemon/.hex"]);
}

#[test]
fn a_variant_of_the_brief_only_builds_no_folder() {
    let mut part = Harnesses::default();
    part.add(Box::new(Hex));
    let piece = Piece {
        place: Place::Brief,
        path: "end".into(),
        action: Do::Add,
        text: Some("Mind the dragons.".into()),
    };
    let world = world(&part, true, vec![piece]);
    let Effect::Run {
        launch,
        program,
        before,
        ..
    } = effect(&mut part, &world)
    else {
        panic!("not a run");
    };
    assert_eq!(launch.variant_folder, None);
    assert_eq!(var(&program, "HEX_HOME"), [WORK]);
    assert!(before.expect("the trust step").argv[1] == "trust-folder");
    assert!(launch.brief.task.contains("Mind the dragons."));
}

#[test]
fn a_runtime_that_takes_no_corpus_pieces_fails_the_start_naming_the_piece() {
    let mut part = Harnesses::default();
    part.add(Box::new(Hex));
    let world = world(&part, true, vec![config_piece()]);
    let Outcome::Failed(why) = part.carry_out(&start(), &world, 0) else {
        panic!("it started");
    };
    assert!(why.contains("variant lamp"), "{why}");
    assert!(why.contains("hex takes no corpus pieces"), "{why}");
    assert!(why.contains("config piece add CLAUDE.md"), "{why}");

    // The same variant with no folder to build in fails too.
    let mut part = Harnesses::default();
    part.add(Box::new(Hex));
    part.add_corpus(Box::new(HexCorpus));
    let mut world = self::world(&part, true, vec![config_piece()]);
    world.variant_folders = None;
    let Outcome::Failed(why) = part.carry_out(&start(), &world, 0) else {
        panic!("it started");
    };
    assert!(why.contains("no folder for variant folders"), "{why}");
}

/// What builds `hex`'s variant folders: only the variable its sign-in is read
/// through matters to the programs the part gives.
struct HexCorpus;

impl Corpus for HexCorpus {
    fn id(&self) -> &'static str {
        "hex"
    }
    fn corpus_layout(&self, _base: &corpus::Base) -> Result<corpus::Layout, String> {
        Err("not built here".into())
    }
    fn variant_edits(
        &self,
        _layout: &corpus::Layout,
        _work_folder: Option<&Path>,
        _pieces: &[Piece],
    ) -> Result<Vec<corpus::Edit>, String> {
        Err("not built here".into())
    }
    fn credential_var(&self) -> Option<String> {
        Some("HEX_LOGIN".into())
    }
}
