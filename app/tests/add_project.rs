//! Add project's questions, without a window: which of the core's questions the screens ask and
//! in which order, that each field's label and help line are the question and the comment of its
//! key from the core, and what Next and Add send.

use gpui::SharedString;
use temet_work_app::composites::projects::add_project_dialog::{
    AddDraft, Answers, answers, asked, fields, named, problem, said,
};
use temet_work_core::files::{self, AddAnswers, File, KEYS, QUESTIONS, Question, RepoSays};
use temet_work_core::model::Step;

/// What `github:ankh-morpork/rota` says, with its checkout at `path` when it was given as a
/// folder, and the groups and agents the machine file lists.
fn rota(path: Option<&str>) -> RepoSays {
    RepoSays {
        repo: "github:ankh-morpork/rota".into(),
        id: "rota".into(),
        tracker: "github".into(),
        ci: true,
        setup: Some("uv sync".into()),
        lock_file: Some("uv.lock".into()),
        has_file: false,
        path: path.map(Into::into),
        groups: vec!["watch".into(), "planning".into()],
        agents: vec!["steady".into()],
        no_effort: vec!["gemini".into()],
    }
}

fn given(pairs: &[(&'static str, &str)]) -> Answers {
    pairs
        .iter()
        .map(|(flag, text)| (*flag, SharedString::from(text.to_string())))
        .collect()
}

fn flags(asked: &[&Question]) -> Vec<&'static str> {
    asked.iter().map(|q| q.flag).collect()
}

/// A new group whose agent is new too: no group and no agent of the machine file.
fn new_group_and_agent() -> Answers {
    given(&[("group", "night-watch"), ("agent", "deep")])
}

#[test]
fn a_repository_with_no_checkout_a_new_group_and_agent_is_asked_every_question_in_order() {
    let shown = asked(&rota(None), &new_group_and_agent());
    let all: Vec<&str> = QUESTIONS.iter().map(|q| q.flag).collect();
    assert_eq!(flags(&shown), all);
}

#[test]
fn a_folder_joining_a_group_the_machine_file_lists_is_asked_its_authors_and_group() {
    // Its id is the repository's, as `temet-work add` takes it: no question.
    let folder = rota(Some("/home/vimes/src/rota"));
    let shown = asked(&folder, &given(&[("group", "watch")]));
    assert_eq!(flags(&shown), ["authors", "group"]);
    // Before a group is answered, nothing after it is asked.
    assert_eq!(
        flags(&asked(&folder, &Answers::new())),
        ["authors", "group"]
    );
    // A group the machine file does not list is a new one, asked its stages and agent.
    assert_eq!(
        flags(&asked(&folder, &given(&[("group", "night-watch")]))),
        ["authors", "group", "does", "agent"]
    );
}

#[test]
fn a_new_group_naming_an_agent_the_machine_file_lists_is_asked_no_runtime_model_or_effort() {
    let says = rota(None);
    let source = "github:ankh-morpork/rota";
    // As `add` asks them: the runtime, model and effort only for an agent the file lacks.
    let mut typed = given(&[
        ("path", "/home/vimes/src/rota"),
        ("authors", "2"),
        ("group", "night-watch"),
        ("does", "refine, author"),
        ("agent", "steady"),
        ("runtime", "claude"),
        ("model", "opus"),
        ("effort", "high"),
    ]);
    let shown = asked(&says, &typed);
    assert_eq!(flags(&shown), ["path", "authors", "group", "does", "agent"]);
    // What was typed for them before the agent was changed is not sent.
    let sent = answers(source, &shown, &typed).expect("every needed answer");
    assert_eq!(sent.agent.as_deref(), Some("steady"));
    assert_eq!((sent.runtime, sent.model, sent.effort), (None, None, None));
    // Before the agent is answered, nothing after it is asked.
    typed.remove("agent");
    assert_eq!(
        flags(&asked(&says, &typed)),
        ["path", "authors", "group", "does", "agent"]
    );
    // A new agent is asked all three, and Next waits for its runtime, model and effort, as
    // `add` refuses a new agent on a runtime that takes an effort without any of them.
    typed.insert("agent", "deep".into());
    let shown = asked(&says, &typed);
    assert_eq!(
        flags(&shown),
        [
            "path", "authors", "group", "does", "agent", "runtime", "model", "effort"
        ]
    );
    let sent = answers(source, &shown, &typed).expect("every needed answer");
    assert_eq!(
        (
            sent.runtime.as_deref(),
            sent.model.as_deref(),
            sent.effort.as_deref()
        ),
        (Some("claude"), Some("opus"), Some("high"))
    );
    for needed in ["runtime", "model", "effort"] {
        let mut lacking = typed.clone();
        lacking.remove(needed);
        assert_eq!(answers(source, &shown, &lacking), None, "{needed}");
    }
    // A runtime that takes no effort is asked none, and sends none.
    typed.insert("runtime", "gemini".into());
    typed.insert("model", "gemini-2.5-pro".into());
    typed.remove("effort");
    let shown = asked(&says, &typed);
    assert_eq!(
        flags(&shown),
        [
            "path", "authors", "group", "does", "agent", "runtime", "model"
        ]
    );
    let sent = answers(source, &shown, &typed).expect("every needed answer");
    assert_eq!(sent.effort, None);
}

#[test]
fn each_fields_label_is_its_question_and_its_help_the_comment_of_its_key() {
    let shown = asked(&rota(None), &new_group_and_agent());
    let drawn = fields(&shown);
    assert_eq!(drawn.len(), QUESTIONS.len());
    // Each is compared with the core's table as it is now, so a question or a comment changed in
    // the core changes the screen with it, or fails here.
    for (field, q) in drawn.iter().zip(QUESTIONS) {
        assert_eq!(field.flag, q.flag);
        assert_eq!(field.label, q.ask, "{}'s label", q.flag);
        let key = KEYS
            .iter()
            .find(|k| k.file == q.file && k.table == q.table && k.name == q.key)
            .unwrap_or_else(|| panic!("{} gives a key of files::KEYS", q.flag));
        assert!(!key.comment.is_empty(), "{}'s key has a comment", q.flag);
        assert_eq!(field.help, key.comment, "{}'s help", q.flag);
    }
    // A question the app has no text for is drawn from the question alone: its ask, and the
    // comment of the key it names.
    let made_up: &'static Question = Box::leak(Box::new(Question {
        flag: "authors",
        ask: "How many watchmen walk the night shift?",
        file: File::Machine,
        table: "project",
        key: "path",
    }));
    let field = fields(&[made_up])[0];
    assert_eq!(field.label, "How many watchmen walk the night shift?");
    assert_eq!(field.help, files::comment(File::Machine, "project", "path"));
}

#[test]
fn next_waits_for_each_needed_answer_and_sends_only_what_was_asked() {
    let says = rota(None);
    let mut typed = given(&[
        ("path", "/home/vimes/src/rota"),
        ("authors", "2"),
        ("group", "night-watch"),
        ("does", "refine, author review"),
        ("agent", "deep"),
        ("runtime", "claude"),
        ("model", "opus"),
        ("effort", "high"),
    ]);
    let source = "github:ankh-morpork/rota";
    let shown = asked(&says, &typed);
    assert_eq!(
        answers(source, &shown, &typed),
        Some(AddAnswers {
            source: source.into(),
            path: Some("/home/vimes/src/rota".into()),
            // The repository's id, as add takes it: no question asks it.
            id: None,
            authors: Some("2".into()),
            group: Some("night-watch".into()),
            does: vec![Step::Refine, Step::Author, Step::Review],
            agent: Some("deep".into()),
            runtime: Some("claude".into()),
            model: Some("opus".into()),
            effort: Some("high".into()),
            no_group: false,
        })
    );
    // Joining a group the machine file lists sends no stages or agent, though they were typed.
    typed.insert("group", "watch".into());
    let shown = asked(&says, &typed);
    let sent = answers(source, &shown, &typed).expect("every needed answer");
    assert_eq!(
        (sent.does, sent.agent, sent.runtime),
        (Vec::new(), None, None)
    );
    // An authors answer add would refuse holds Next back, with add's reason on the field.
    typed.insert("authors", "0".into());
    assert_eq!(answers(source, &shown, &typed), None);
    assert!(problem("authors", "0").is_some_and(|why| why.contains("at least 1")));
    assert!(problem("does", "refine, deploy").is_some());
    // So does a needed answer left empty.
    typed.insert("authors", "main".into());
    typed.remove("path");
    assert_eq!(answers(source, &shown, &typed), None);
}

#[test]
fn the_source_screen_lists_what_the_repository_says() {
    let lines = |says: &RepoSays, source: &str| -> Vec<(&str, String)> {
        said(says, source)
            .into_iter()
            .map(|(label, value, _)| (label, value.to_string()))
            .collect()
    };
    let folder = "/home/vimes/src/rota";
    assert_eq!(
        lines(&rota(Some(folder)), folder),
        [
            ("Repository", "github:ankh-morpork/rota".to_string()),
            ("Tracker", "github".to_string()),
            ("Checkout", folder.to_string()),
            ("CI", "Yes".to_string()),
            ("Setup", "uv sync".to_string()),
            ("Lock file", "uv.lock".to_string()),
            ("Project file", "None on its default branch".to_string()),
        ]
    );
    // With no checkout here nothing of the repository was read: the name typed is not
    // repeated, and no CI, setup or project file is claimed.
    let bare = RepoSays {
        ci: false,
        setup: None,
        lock_file: None,
        ..rota(None)
    };
    assert_eq!(
        lines(&bare, "github:ankh-morpork/rota"),
        [
            ("Tracker", "github".to_string()),
            ("Checkout", "None on this machine".to_string()),
        ]
    );
    // What was read for another source is not shown for this one.
    let draft = AddDraft {
        source: "github:ankh-morpork/watch".into(),
        read: Some(("github:ankh-morpork/rota".into(), rota(None))),
        ..AddDraft::default()
    };
    assert!(draft.says().is_none());
}

#[test]
fn a_refusal_marks_the_questions_whose_flags_it_names() {
    // `--id` is a flag of no question: the id is the repository's.
    assert!(
        named(
            "/home/vimes/.config/temet-work/config.toml lists project clacks already; give another with --id"
        )
        .is_empty()
    );
    assert_eq!(
        named("there is no terminal to ask at, so give the flags: --runtime, --model"),
        ["runtime", "model"]
    );
    // `--ids` is no flag of a question, and a refusal that names none marks nothing.
    assert!(named("no --ids here").is_empty());
    assert!(named("git clone failed: fatal: Could not read from remote repository.").is_empty());
}
