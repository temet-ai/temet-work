//! AddProjectDialog: the window's Add project, in three screens that ask the questions of
//! `temet-work add`, in its order, and send what `add` runs.
//!
//! Source takes the folder or repository; Read asks the daemon what it says (`read_repo`) and the
//! screen lists it ([`said`]): its code host and name, tracker, and from a checkout its CI, setup
//! and the lock file the setup comes from, and whether its default branch has the project file.
//! Nothing on it is asked about. Questions asks the questions of [`QUESTIONS`] that `add` would
//! ask, in that order ([`asked`]): each field's label is the question and its help line the
//! comment of the key its answer gives, from `files::KEYS` ([`Question::help`]). The id is one of
//! them, filled in with the one the repository gives; at a terminal `add` takes that id unasked,
//! and another only as `--id`. Files shows both files as the daemon's answer to `add_project`
//! with `print` gives them; Add sends it without `print` and shows what the daemon did, or why it
//! did not. A refusal marks the fields whose flags it names ([`named`]). The page holds the
//! screen, the answers and what is being sent ([`AddDraft`]); the dialog draws them and hands
//! each press to the page ([`AddEvent`]).

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    App, ClickEvent, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};
use temet_work_core::files::{AddAnswers, Authors, QUESTIONS, Question, RepoSays};
use temet_work_core::model::Step;

use crate::components::Intent;
use crate::components::controls::button::Button;
use crate::components::controls::form_group::FormGroup;
use crate::components::controls::input_group::InputGroup;
use crate::components::controls::segmented_control::{SegmentedControl, SegmentedControlOption};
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
    /// Read: ask the daemon what the source says.
    Read,
    /// The answer to the question with this flag, as now typed or picked.
    Answer(&'static str, SharedString),
    Back,
    /// Next: from Source to Questions, or from Questions to Files, which sends `add_project` with
    /// `print`.
    Next,
    /// Add: sends `add_project`.
    Add,
    /// The close button, Escape, the backdrop, Cancel or Close.
    Close,
}

/// The questions an answer is needed for before Next. `id` has what the repository says, the
/// effort may be left out, and the runtime and model are needed only for a new agent, which
/// the window cannot tell ([`asked`]).
const NEEDED: [&str; 5] = ["path", "authors", "group", "does", "agent"];

/// The questions of [`QUESTIONS`] the Questions screen asks, in that order, as `temet-work add`
/// asks them: `path` only when the repository has no checkout here (`says.path`); `does` and
/// `agent` only for a new group, one whose id is not among `groups`, the groups the view lists.
///
/// `add` asks `runtime`, `model` and `effort` only for an agent the machine file lacks, and the
/// machine file's agents are not in the view. The simplest choice that keeps `add`'s order is to
/// ask them with `does` and `agent`, whenever the group is new, and send only what was answered:
/// `add` writes them only for an agent the file lacks, ignores them for one it has, and for a new
/// agent without a runtime or model refuses, naming them. A question this list does not name is
/// asked.
pub fn asked(
    says: &RepoSays,
    answers: &Answers,
    groups: &[SharedString],
) -> Vec<&'static Question> {
    let group = answers.get("group").map_or("", |g| g.trim());
    let new_group = !group.is_empty() && !groups.iter().any(|g| g.as_ref() == group);
    QUESTIONS
        .iter()
        .filter(|q| match q.flag {
            "path" => says.path.is_none(),
            "does" | "agent" | "runtime" | "model" | "effort" => new_group,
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
/// each that needs one has an answer that reads ([`NEEDED`], [`problem`]); a question not asked
/// sends nothing.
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
            if NEEDED.contains(&q.flag) {
                return None;
            }
            continue;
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

/// What the repository says, as the Source screen lists it.
///
/// Each row is a label, its value, and whether the value is in the code face. The repository's
/// name is left out when it is what was typed. A repository with no checkout here is read from
/// nothing: `read_repo` gives its CI, setup, lock file and project file only from a checkout, so
/// those rows are left out and the checkout row says there is none.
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
    groups: Vec<SharedString>,
    is_open: bool,
    on_event: Option<OnEvent>,
}

impl AddProjectDialog {
    /// The dialog showing `draft`.
    pub fn new(draft: AddDraft) -> Self {
        Self {
            draft,
            groups: Vec::new(),
            is_open: false,
            on_event: None,
        }
    }

    /// The ids of the groups the view lists: a group answer among them is an existing group,
    /// and they are offered under the group's field.
    pub fn groups(mut self, groups: Vec<SharedString>) -> Self {
        self.groups = groups;
        self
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
                let source = FormGroup::new().label("Folder or repository").child(
                    div()
                        .flex()
                        .gap(space::s3(cx))
                        .child(div().flex_1().min_w_0().child(field))
                        .child(read),
                );
                let facts = says.as_ref().map(|says| {
                    div()
                        .debug_selector(|| "add-says".into())
                        .child(PropertyList::new(
                            said(says, &d.source)
                                .into_iter()
                                .map(|(label, value, mono)| {
                                    PropertyItem::new(label, value).mono(mono)
                                })
                                .collect(),
                        ))
                });
                let actions = vec![
                    Button::new("add-cancel")
                        .text("Cancel")
                        .disabled(busy)
                        .on_click(press(&on_event, AddEvent::Close))
                        .into_any_element(),
                    Button::new("add-next")
                        .text("Next")
                        .intent(Intent::Primary)
                        .disabled(busy || says.is_none())
                        .on_click(press(&on_event, AddEvent::Next))
                        .into_any_element(),
                ];
                let body = div().child(source).children(facts).into_any_element();
                (SharedString::from("Add project"), body, actions)
            }
            AddScreen::Questions => {
                let says = says.clone().unwrap_or_default();
                let asked = asked(&says, &d.answers, &self.groups);
                let ready = answers(&d.source, &asked, &d.answers).is_some();
                let refused = d.not_done.as_deref().map_or_else(Vec::new, named);
                let rows = fields(&asked).into_iter().map(|f| {
                    let value = d.answers.get(f.flag).cloned().unwrap_or_default();
                    let why = problem(f.flag, &value);
                    let input = {
                        let on_event = on_event.clone();
                        let flag = f.flag;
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
                    };
                    // The groups the view lists, under the group's field after a muted
                    // "Existing": one picks it, and the one answered shows as chosen.
                    let groups = (f.flag == "group" && !self.groups.is_empty()).then(|| {
                        let on_event = on_event.clone();
                        let mut control = SegmentedControl::new(
                            "add-groups",
                            self.groups
                                .iter()
                                .map(|g| SegmentedControlOption {
                                    label: g.clone(),
                                    value: g.clone(),
                                })
                                .collect(),
                        )
                        .intent(Intent::Primary)
                        .on_value_change(move |value, window, cx| {
                            if let Some(handler) = on_event.as_ref() {
                                handler(&AddEvent::Answer("group", value.clone()), window, cx);
                            }
                        });
                        if !value.trim().is_empty() {
                            control = control.value(value.trim().to_string());
                        }
                        div()
                            .flex()
                            .items_center()
                            .gap(space::s4(cx))
                            .mt(space::s2(cx))
                            .child(Text::new(TextRole::Muted).child("Existing"))
                            .child(control)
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
                                .children(groups),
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
                let done = d.done.clone().map(|text| {
                    div()
                        .debug_selector(|| "add-done".into())
                        .mb(space::s5(cx))
                        .child(
                            Callout::new().intent(Intent::Success).children(
                                text.lines()
                                    .map(|line| div().child(line.to_string()))
                                    .collect::<Vec<_>>(),
                            ),
                        )
                });
                // A line stays one line, as in an editor, and the panel scrolls sideways: a
                // key's comment wrapped under it would read as a line of its own.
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

        // Its own close button is `add-dialog-close`, apart from the footer's `add-close`: two
        // buttons of one id in one dialog share their click state.
        let mut dialog = Dialog::new("add-dialog")
            .is_open(self.is_open)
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
