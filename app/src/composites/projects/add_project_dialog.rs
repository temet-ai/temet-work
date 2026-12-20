//! AddProjectDialog: the window's Add project, in three screens that ask the questions of
//! `temet-work add` in its order: Source lists what the repository says ([`said`]), Questions
//! asks ([`asked`]), and Files shows both files and sends them with Add.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    App, ClickEvent, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};
use temet_work_view::files::{AddAnswers, Authors, Lacks, QUESTIONS, Question, RepoSays};
use temet_work_view::model::Step;

use crate::components::Intent;
use crate::components::controls::button::Button;
use crate::components::controls::form_group::FormGroup;
use crate::components::controls::input_group::InputGroup;
use crate::components::controls::segmented_control::{SegmentedControl, SegmentedControlOption};
use crate::components::controls::select_field::SelectField;
use crate::components::feedback::callout::Callout;
use crate::components::labels::icon::IconName;
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::property_list::{PropertyItem, PropertyList};
use crate::components::overlays::dialog::Dialog;
use crate::components::surfaces::cut_panel::CutPanel;
use crate::theme::space;

/// Which of the three screens is on show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AddScreen {
    /// The folder or repository, and what it says.
    #[default]
    Source,
    /// The questions the repository leaves open.
    Questions,
    /// Both files as Add would write them, then what Add did.
    Files,
}

/// What is being sent, whose button is busy until the daemon answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddSending {
    /// `read_repo`, from Read.
    Read,
    /// `add_project` with `print`, from the questions' Next.
    Print,
    /// `add_project`, from Add.
    Add,
}

/// The answers given so far, by the flag of their question.
pub type Answers = BTreeMap<&'static str, SharedString>;

/// Everything the dialog shows. The page holds it while the dialog is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AddDraft {
    pub screen: AddScreen,
    /// The folder or repository, as typed.
    pub source: SharedString,
    /// What the repository says, with the source it was read for.
    pub read: Option<(SharedString, RepoSays)>,
    pub answers: Answers,
    pub sending: Option<AddSending>,
    /// Why the last send was not done: the daemon's refusal word for word, or why it could not
    /// be asked.
    pub not_done: Option<SharedString>,
    /// Both files as Add would write them: the daemon's answer to `add_project` with `print`.
    pub files: Option<SharedString>,
    /// What Add did: the daemon's answer to `add_project`.
    pub done: Option<SharedString>,
}

impl AddDraft {
    /// What the repository says, when it was read for the source as it is typed now.
    pub fn says(&self) -> Option<&RepoSays> {
        self.read
            .as_ref()
            .filter(|(source, _)| source.as_ref() == self.source.trim())
            .map(|(_, says)| says)
    }
}

/// A press in the dialog, for the page to act on.
#[derive(Clone, Debug, PartialEq)]
pub enum AddEvent {
    /// The folder or repository, as now typed.
    Source(SharedString),
    /// Choose folder: the system's folder picker, whose folder is then read.
    Choose,
    /// Read: ask the daemon what the source says.
    Read,
    /// Enroll: sends `add_project` with the daemon's own defaults.
    Enroll,
    /// Change: the questions, filled with the defaults.
    Change,
    /// Open project: the one that has the folder, or the one just enrolled.
    Open(SharedString),
    /// The answer to the question with this flag, as now typed or picked.
    Answer(&'static str, SharedString),
    Back,
    /// Next: from Source to Questions, or from Questions to Files, which sends `add_project` with
    /// `print`.
    Next,
    /// Add: sends `add_project`.
    Add,
    /// The close button or Close, and Escape or the backdrop while nothing typed would be lost.
    Close,
}

/// The questions of [`QUESTIONS`] the Questions screen asks, in that order, as `temet-work add`
/// asks them: `path` with no checkout here, `does` and `agent` for a new group, `runtime`, `model`
/// and `effort` for a new agent too, and `effort` only when its runtime takes one. Any other is asked.
pub fn asked(says: &RepoSays, answers: &Answers) -> Vec<&'static Question> {
    let new = |flag: &str, listed: &[String]| {
        let id = answers.get(flag).map_or("", |a| a.trim());
        !id.is_empty() && !listed.iter().any(|l| l == id)
    };
    let new_group = new("group", &says.groups);
    let new_agent = new_group && new("agent", &says.agents);
    let runtime = answers.get("runtime").map_or("", |a| a.trim());
    let takes_effort = !says.no_effort.iter().any(|r| r == runtime);
    QUESTIONS
        .iter()
        .filter(|q| match q.flag {
            "path" => says.path.is_none(),
            "does" | "agent" => new_group,
            "runtime" | "model" => new_agent,
            "effort" => new_agent && takes_effort,
            _ => true,
        })
        .collect()
}

/// A question as the screen draws it: its label is the question, its help line the comment of
/// the key its answer gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddField {
    pub flag: &'static str,
    pub label: &'static str,
    pub help: &'static str,
}

/// What Enroll sends for what the daemon read of the source: its defaults, or for a folder with no
/// repository the one to make. None while there is nothing to enroll or no name for it yet.
pub fn enrolls(draft: &AddDraft) -> Option<AddAnswers> {
    let says = draft.says().filter(|says| says.enrolled.is_none())?;
    if let Some(lacks) = says.lacks {
        let name = draft.answers.get(CREATE).map_or("", |name| name.trim());
        let named = name.split('/').filter(|part| !part.is_empty()).count() == 2;
        let pushed = lacks == Lacks::Push;
        return (lacks.made() && (named || pushed)).then(|| AddAnswers {
            source: draft.source.trim().to_string(),
            create: named.then(|| name.to_string()),
            public: draft
                .answers
                .get(PUBLIC)
                .is_some_and(|kind| kind == "public"),
            ..AddAnswers::default()
        });
    }
    says.defaults.as_deref().cloned()
}

/// What Enroll will do, in labelled rows: who works the project, and that it begins paused.
fn plan_rows(defaults: &AddAnswers) -> Vec<(&'static str, SharedString, bool)> {
    let word = |value: &Option<String>| SharedString::from(value.clone().unwrap_or_default());
    vec![
        ("Group", word(&defaults.group), true),
        ("Agent", word(&defaults.agent), true),
        ("Authors", word(&defaults.authors), false),
        (
            "Automatic work",
            "Paused until you press Start".into(),
            false,
        ),
    ]
}

/// The answers the questions begin with: the daemon's defaults.
pub fn filled(defaults: &AddAnswers) -> Answers {
    let does: Vec<&str> = defaults.does.iter().map(|step| step.name()).collect();
    let does = (!does.is_empty()).then(|| does.join(", "));
    [
        ("path", &defaults.path),
        ("authors", &defaults.authors),
        ("group", &defaults.group),
        ("does", &does),
        ("agent", &defaults.agent),
        ("runtime", &defaults.runtime),
        ("model", &defaults.model),
        ("effort", &defaults.effort),
    ]
    .into_iter()
    .filter_map(|(flag, value)| Some((flag, value.clone()?.into())))
    .collect()
}

/// The answers for the repository to make: its name, and whether it is public.
pub const CREATE: &str = "create";
pub const PUBLIC: &str = "public";

/// The fields of the questions `asked`, in their order.
pub fn fields(asked: &[&'static Question]) -> Vec<AddField> {
    asked
        .iter()
        .map(|q| AddField {
            flag: q.flag,
            label: q.ask,
            help: q.help(),
        })
        .collect()
}

/// What the daemon offers for the question `flag`: the runtimes it has, then the models and the
/// efforts of the runtime answered. None when it names none, as an older daemon's answer does.
pub fn offered(flag: &str, says: &RepoSays, answers: &Answers) -> Vec<String> {
    if flag == "runtime" {
        return says.offers.iter().map(|o| o.runtime.clone()).collect();
    }
    let runtime = answers.get("runtime").map_or("", |a| a.trim());
    let Some(offer) = says.offers.iter().find(|o| o.runtime == runtime) else {
        return Vec::new();
    };
    match flag {
        "model" => offer
            .models
            .iter()
            .filter(|m| !m.contains('*'))
            .cloned()
            .collect(),
        "effort" => offer.efforts.clone(),
        _ => Vec::new(),
    }
}

/// A row of `options` of which one answers the question `flag`.
fn picks(
    id: String,
    flag: &'static str,
    options: &[String],
    value: &SharedString,
    on_event: &Option<OnEvent>,
) -> SegmentedControl {
    let on_event = on_event.clone();
    let options = options
        .iter()
        .map(|o| SegmentedControlOption {
            label: o.clone().into(),
            value: o.clone().into(),
        })
        .collect();
    let mut control = SegmentedControl::new(SharedString::from(id), options)
        .intent(Intent::Primary)
        .on_value_change(move |value, window, cx| {
            if let Some(handler) = on_event.as_ref() {
                handler(&AddEvent::Answer(flag, value.clone()), window, cx);
            }
        });
    if !value.trim().is_empty() {
        control = control.value(value.trim().to_string());
    }
    control
}

/// The stages a `does` answer names, as `add` reads its flag.
fn steps(text: &str) -> Result<Vec<Step>, String> {
    text.split([',', ' '])
        .filter(|s| !s.is_empty())
        .map(Step::parse)
        .collect()
}

/// Why the answer `text` to the question `flag` does not read, as `add` would refuse it; none
/// for an answer that reads or is not given.
pub fn problem(flag: &str, text: &str) -> Option<SharedString> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let why = match flag {
        "authors" => Authors::parse(text).err(),
        "does" => steps(text).err(),
        _ => None,
    };
    why.map(SharedString::from)
}

/// The flags of the questions a refusal names, as `add` names what it lacks or refuses
/// (`give another with --id`, `give the flags: --runtime, --model`), in [`QUESTIONS`] order:
/// their fields are marked, and a refusal of Add that names one goes back to the questions.
pub fn named(why: &str) -> Vec<&'static str> {
    QUESTIONS
        .iter()
        .map(|q| q.flag)
        .filter(|flag| {
            let flag = format!("--{flag}");
            why.match_indices(&flag).any(|(at, _)| {
                why[at + flag.len()..]
                    .chars()
                    .next()
                    .is_none_or(|c| !(c.is_alphanumeric() || c == '-' || c == '_'))
            })
        })
        .collect()
}

/// What Next and Add send for the source `source`: the answers to the questions `asked`, once
/// each has an answer that reads ([`problem`]), as `add` refuses one without (a new agent's
/// effort too, when [`asked`] asks it); a question not asked sends nothing.
pub fn answers(source: &str, asked: &[&'static Question], given: &Answers) -> Option<AddAnswers> {
    let mut a = AddAnswers {
        source: source.trim().to_string(),
        ..AddAnswers::default()
    };
    if a.source.is_empty() {
        return None;
    }
    for q in asked {
        let text = given.get(q.flag).map_or("", |t| t.trim());
        if text.is_empty() {
            return None;
        }
        if problem(q.flag, text).is_some() {
            return None;
        }
        let value = Some(text.to_string());
        match q.flag {
            "path" => a.path = value,
            "id" => a.id = value,
            "authors" => a.authors = value,
            "group" => a.group = value,
            "does" => a.does = steps(text).ok()?,
            "agent" => a.agent = value,
            "runtime" => a.runtime = value,
            "model" => a.model = value,
            "effort" => a.effort = value,
            _ => {}
        }
    }
    Some(a)
}

/// What the repository says, as the Source screen lists it: each row a label, its value, and
/// whether the value is in the code face. Rows `read_repo` gives only from a checkout are left
/// out without one, and the name is left out when it is what was typed.
pub fn said(says: &RepoSays, source: &str) -> Vec<(&'static str, SharedString, bool)> {
    let or_none = |v: &Option<String>| {
        v.as_deref()
            .map_or_else(|| SharedString::from("None"), |v| v.to_string().into())
    };
    let mut out = Vec::new();
    if says.repo != source.trim() {
        out.push(("Repository", says.repo.clone().into(), true));
    }
    out.push(("Tracker", says.tracker.clone().into(), false));
    let Some(path) = &says.path else {
        out.push(("Checkout", "None on this machine".into(), false));
        return out;
    };
    out.push(("Checkout", path.clone().into(), true));
    out.push(("CI", if says.ci { "Yes" } else { "None" }.into(), false));
    out.push(("Setup", or_none(&says.setup), says.setup.is_some()));
    out.push((
        "Lock file",
        or_none(&says.lock_file),
        says.lock_file.is_some(),
    ));
    out.push((
        "Project file",
        if says.has_file {
            "On its default branch"
        } else {
            "None on its default branch"
        }
        .into(),
        false,
    ));
    out
}

type OnEvent = Rc<dyn Fn(&AddEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct AddProjectDialog {
    draft: AddDraft,
    is_open: bool,
    on_event: Option<OnEvent>,
}

impl AddProjectDialog {
    /// The dialog showing `draft`.
    pub fn new(draft: AddDraft) -> Self {
        Self {
            draft,
            is_open: false,
            on_event: None,
        }
    }

    pub fn is_open(mut self, open: bool) -> Self {
        self.is_open = open;
        self
    }

    /// Called with each press and each change of a field.
    pub fn on_event(
        mut self,
        handler: impl Fn(&AddEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(handler));
        self
    }
}

/// A click handler that hands `event` to the page.
fn press(
    on_event: &Option<OnEvent>,
    event: AddEvent,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let on_event = on_event.clone();
    move |_, window, cx| {
        if let Some(handler) = on_event.as_ref() {
            handler(&event, window, cx);
        }
    }
}

/// What Add or Enroll did, in the daemon's lines.
fn done(text: SharedString) -> gpui::Div {
    let lines: Vec<_> = text
        .lines()
        .map(|line| div().child(line.to_string()))
        .collect();
    div()
        .debug_selector(|| "add-done".into())
        .mb(gpui::px(16.))
        .child(Callout::new().intent(Intent::Success).children(lines))
}

/// For a folder that lacks something: what it lacks, and the repository to make for it.
fn making(
    says: &RepoSays,
    draft: &AddDraft,
    busy: bool,
    on_event: &Option<OnEvent>,
    cx: &App,
) -> gpui::Div {
    let lacks = says.lacks.unwrap_or(Lacks::Unknown);
    let files = says.files.unwrap_or_default();
    let name = draft.answers.get(CREATE).cloned().unwrap_or_default();
    let handler = on_event.clone();
    let field = InputGroup::new("add-create")
        .fill(true)
        .disabled(busy)
        .placeholder("owner/name")
        .value(name)
        .on_change(move |text, window, cx| {
            if let Some(handler) = handler.as_ref() {
                handler(&AddEvent::Answer(CREATE, text.clone()), window, cx);
            }
        });
    let kind = draft.answers.get(PUBLIC).cloned();
    let kind = kind.unwrap_or_else(|| "private".into());
    let kinds = ["private".to_string(), "public".to_string()];
    let asks = lacks.made() && lacks != Lacks::Push;
    div()
        .debug_selector(|| "add-makes".into())
        .flex()
        .flex_col()
        .gap(space::s4(cx))
        .child(Callout::new().child(if lacks.made() {
            format!(
                "The folder {}. temet-work can make what is missing and push {files} file{}.",
                lacks.words(),
                if files == 1 { "" } else { "s" }
            )
        } else {
            format!("The folder {}.", lacks.words())
        }))
        .children(asks.then(|| FormGroup::new().label("New GitHub repository").child(field)))
        .children(asks.then(|| {
            FormGroup::new().label("Who can see it").child(picks(
                "add-public".into(),
                PUBLIC,
                &kinds,
                &kind,
                on_event,
            ))
        }))
}

impl RenderOnce for AddProjectDialog {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let d = &self.draft;
        let busy = d.sending.is_some();
        let on_event = self.on_event.clone();
        let says = d.says().cloned();
        let not_done = d.not_done.clone().map(|why| {
            div()
                .debug_selector(|| "add-not-done".into())
                .mb(space::s5(cx))
                .child(Callout::new().intent(Intent::Danger).child(why))
        });
        let back = Button::new("add-back")
            .text("Back")
            .disabled(busy)
            .on_click(press(&on_event, AddEvent::Back));

        let (title, body, actions) = match d.screen {
            AddScreen::Source => {
                let field = {
                    let on_event = on_event.clone();
                    InputGroup::new("add-source")
                        .fill(true)
                        .disabled(busy)
                        .placeholder("A folder, github:owner/name or gitlab:group/name")
                        .value(d.source.clone())
                        .on_change(move |text, window, cx| {
                            if let Some(handler) = on_event.as_ref() {
                                handler(&AddEvent::Source(text.clone()), window, cx);
                            }
                        })
                };
                let read = Button::new("add-read")
                    .text("Read")
                    .loading(d.sending == Some(AddSending::Read))
                    .disabled(busy || d.source.trim().is_empty())
                    .on_click(press(&on_event, AddEvent::Read));
                let choose = Button::new("add-choose")
                    .text("Choose folder")
                    .tooltip("Or drop a folder on the window")
                    .icon(IconName::FolderOpen)
                    .disabled(busy)
                    .on_click(press(&on_event, AddEvent::Choose));
                let source = FormGroup::new().label("Folder or repository").child(
                    div()
                        .flex()
                        .gap(space::s3(cx))
                        .child(div().flex_1().min_w_0().child(field))
                        .child(choose)
                        .child(read),
                );
                let lacks = says.as_ref().and_then(|says| says.lacks);
                let make = says
                    .as_ref()
                    .filter(|_| lacks.is_some())
                    .map(|says| making(says, d, busy, &on_event, cx).into_any_element());
                let done = d.done.clone().map(done);
                let facts = says.as_ref().filter(|_| lacks.is_none()).map(|says| {
                    let plan = says.defaults.as_deref().filter(|_| says.enrolled.is_none());
                    let plan = plan.map(plan_rows).unwrap_or_default();
                    let has = says.enrolled.clone();
                    let has = has.map(|id| ("Enrolled as", SharedString::from(id), true));
                    div()
                        .debug_selector(|| "add-says".into())
                        .child(PropertyList::new(
                            said(says, &d.source)
                                .into_iter()
                                .chain(has)
                                .chain(plan)
                                .map(|(label, value, mono)| {
                                    PropertyItem::new(label, value).mono(mono)
                                })
                                .collect(),
                        ))
                });
                let close = Button::new("add-cancel")
                    .text(if d.done.is_some() { "Close" } else { "Cancel" })
                    .disabled(busy)
                    .on_click(press(&on_event, AddEvent::Close));
                let mut actions = vec![close.into_any_element()];
                let known = says.as_ref().and_then(|says| says.enrolled.clone());
                let made = says.as_ref().filter(|_| d.done.is_some());
                if let Some(id) = known.or_else(|| made.map(|says| says.id.clone())) {
                    actions.push(
                        Button::new("add-open")
                            .text("Open project")
                            .intent(Intent::Primary)
                            .on_click(press(&on_event, AddEvent::Open(id.into())))
                            .into_any_element(),
                    );
                } else if lacks.is_some() || says.as_ref().is_some_and(|s| s.defaults.is_some()) {
                    if lacks.is_none() {
                        actions.push(
                            Button::new("add-change")
                                .text("Change")
                                .disabled(busy)
                                .on_click(press(&on_event, AddEvent::Change))
                                .into_any_element(),
                        );
                    }
                    actions.push(
                        Button::new("add-enroll")
                            .text(if lacks.is_some() {
                                "Make repository and enroll"
                            } else {
                                "Enroll"
                            })
                            .intent(Intent::Primary)
                            .loading(d.sending == Some(AddSending::Add))
                            .disabled(busy || enrolls(d).is_none())
                            .on_click(press(&on_event, AddEvent::Enroll))
                            .into_any_element(),
                    );
                } else {
                    actions.push(
                        Button::new("add-next")
                            .text("Next")
                            .intent(Intent::Primary)
                            .disabled(busy || says.is_none())
                            .on_click(press(&on_event, AddEvent::Next))
                            .into_any_element(),
                    );
                }
                let body = div()
                    .children(done)
                    .child(source)
                    .children(facts)
                    .children(make)
                    .into_any_element();
                (SharedString::from("Add project"), body, actions)
            }
            AddScreen::Questions => {
                let says = says.clone().unwrap_or_default();
                let asked = asked(&says, &d.answers);
                let ready = answers(&d.source, &asked, &d.answers).is_some();
                let refused = d.not_done.as_deref().map_or_else(Vec::new, named);
                let rows = fields(&asked).into_iter().map(|f| {
                    let value = d.answers.get(f.flag).cloned().unwrap_or_default();
                    let why = problem(f.flag, &value);
                    let flag = f.flag;
                    let offered = offered(flag, &says, &d.answers);
                    let input = if matches!(flag, "runtime" | "effort") && !offered.is_empty() {
                        picks(
                            format!("add-question-{flag}"),
                            flag,
                            &offered,
                            &value,
                            &on_event,
                        )
                        .into_any_element()
                    } else if flag == "model" && !offered.is_empty() {
                        let on_event = on_event.clone();
                        SelectField::new(
                            format!("add-question-{flag}"),
                            value.to_string(),
                            offered,
                            move |text, _, window, cx| {
                                if let Some(handler) = on_event.as_ref() {
                                    let text = text.to_string().into();
                                    handler(&AddEvent::Answer(flag, text), window, cx);
                                }
                            },
                        )
                        .into_any_element()
                    } else {
                        let on_event = on_event.clone();
                        InputGroup::new(SharedString::from(format!("add-question-{flag}")))
                            .fill(true)
                            .disabled(busy)
                            .intent(if why.is_some() || refused.contains(&flag) {
                                Intent::Danger
                            } else {
                                Intent::None
                            })
                            .value(value.clone())
                            .on_change(move |text, window, cx| {
                                if let Some(handler) = on_event.as_ref() {
                                    handler(&AddEvent::Answer(flag, text.clone()), window, cx);
                                }
                            })
                            .into_any_element()
                    };
                    let listed = match flag {
                        "group" => &says.groups[..],
                        "agent" => &says.agents[..],
                        _ => &[],
                    };
                    let existing = (!listed.is_empty()).then(|| {
                        div()
                            .flex()
                            .items_center()
                            .gap(space::s4(cx))
                            .mt(space::s2(cx))
                            .child(Text::new(TextRole::Muted).child("Existing"))
                            .child(picks(
                                format!("add-{flag}s"),
                                flag,
                                listed,
                                &value,
                                &on_event,
                            ))
                    });
                    div()
                        .debug_selector(move || format!("add-field-{}", f.flag))
                        .child(
                            FormGroup::new()
                                .inline(true)
                                .label(f.label)
                                .help(f.help)
                                .error(why)
                                .child(input)
                                .children(existing),
                        )
                });
                let actions = vec![
                    back.into_any_element(),
                    Button::new("add-next")
                        .text("Next")
                        .intent(Intent::Primary)
                        .loading(d.sending == Some(AddSending::Print))
                        .disabled(busy || !ready)
                        .on_click(press(&on_event, AddEvent::Next))
                        .into_any_element(),
                ];
                let body = div().children(rows).into_any_element();
                (format!("Add {}", says.repo).into(), body, actions)
            }
            AddScreen::Files => {
                let repo = says.as_ref().map_or("", |s| s.repo.as_str());
                let done = d.done.clone().map(done);
                let files = d.files.clone().map(|files| {
                    CutPanel::new().padded(true).child(
                        div()
                            .id("add-files")
                            .overflow_x_scroll()
                            .child(Text::new(TextRole::Code).whitespace_nowrap().child(files)),
                    )
                });
                let actions = if d.done.is_some() {
                    vec![
                        Button::new("add-close")
                            .text("Close")
                            .on_click(press(&on_event, AddEvent::Close))
                            .into_any_element(),
                    ]
                } else {
                    vec![
                        back.into_any_element(),
                        Button::new("add-add")
                            .text("Add")
                            .intent(Intent::Primary)
                            .loading(d.sending == Some(AddSending::Add))
                            .disabled(busy || d.files.is_none())
                            .on_click(press(&on_event, AddEvent::Add))
                            .into_any_element(),
                    ]
                };
                let body = div().children(done).children(files).into_any_element();
                (format!("Add {repo}").into(), body, actions)
            }
        };

        let typed = !d.source.trim().is_empty() || !d.answers.is_empty();
        let mut dialog = Dialog::new("add-dialog")
            .is_open(self.is_open)
            .unsaved(typed && d.done.is_none())
            .title(title)
            .icon(IconName::Add)
            .widest(true)
            .actions(actions)
            .children(not_done)
            .child(body);
        if let Some(handler) = self.on_event {
            dialog = dialog.on_close(move |window, cx| handler(&AddEvent::Close, window, cx));
        }
        dialog
    }
}
