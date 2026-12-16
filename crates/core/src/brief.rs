//! What an agent is told when it starts. Each role gets its task in full: what to
//! do, what done means, and the one command that reports it done. Agents use the
//! same `temet-work` commands a person does.

use std::ops::Range;
use std::path::PathBuf;

use crate::fit::{self, Entry, Item, Part, Rank};
use crate::ids::IssueId;
use crate::ids::ProjectId;
use crate::launch::Brief;
use crate::model::{Check, Issue, Note, Role};
use crate::placement::ReadersFolder;
use crate::text::indented;
use crate::variants::{Do, Passage, Passages};

/// A work folder an author holds: the project it is a checkout of, the code
/// host's name for that repository, and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// The project.
    pub project: ProjectId,
    /// The code host's name for the repository.
    pub repo: String,
    /// Where the folder is on its machine.
    pub path: String,
}

/// Where an agent runs.
#[derive(Debug, Default)]
pub struct Workplace {
    /// The folder it runs in.
    pub folder: Option<PathBuf>,
    /// Whether another issue's author holds that folder. An investigator is told
    /// so; a refiner, reviewer or arbiter is told to leave its folder alone
    /// either way.
    pub shared: bool,
    /// What a reader's folder is: a checkout of the project shared with its
    /// other readers, or an empty folder. An author's is always empty.
    pub reads: ReadersFolder,
    /// An author's work folders, one per repository the plan names.
    pub held: Vec<Held>,
    /// The text each repository the agent works on adds to its role's brief,
    /// from the files its `[briefs]` names, under the repository's name.
    pub notes: Vec<(ProjectId, String)>,
    /// The notes on the issue the agent's role needs, the latest handoff of
    /// its role first ([`crate::World::brief_notes_for`]).
    pub issue_notes: Vec<Note>,
    /// The passages of the brief a corpus variant withholds, replaces or adds
    /// to ([`crate::variants`]); none for an agent that runs no variant.
    pub passages: Passages,
    /// What the author this agent replaces pushed and posted
    /// ([`crate::handover`]); none for an agent that replaces none.
    pub handover: Option<String>,
}

/// The words every text temet-work types or passes as a task starts with, so a person
/// reading a session's turns tells them from what a person typed.
pub const MARKER: &str = "temet-work:";

/// `text` with [`MARKER`] as its first words.
fn marked(text: impl std::fmt::Display) -> String {
    format!("{MARKER} {text}")
}

/// The one request to preserve local work before an automatic stop.
pub fn before_author_stop(issue: &IssueId, reason: &str, minutes: u64) -> String {
    let unit = if minutes == 1 { "minute" } else { "minutes" };
    marked(format!(
        "Your work on {issue} still has {reason}. Commit and push your changes now so the next author can continue. This session will stop once the work is pushed or in {minutes} {unit}."
    ))
}

/// [`fit::laid_out_spans`] with [`MARKER`] first, counted in the limit.
fn laid_out_spans(mut parts: Vec<Part>) -> (String, Vec<crate::variants::Span>) {
    parts.insert(0, Part::Whole(format!("{MARKER} ")));
    fit::laid_out_spans(parts)
}

/// The text of [`laid_out_spans`].
fn laid_out(parts: Vec<Part>) -> String {
    laid_out_spans(parts).0
}

/// `parts` of passage `which` as a variant leaves them, between the marks of
/// where the passage starts and ends: none when withheld, the replacement
/// alone when replaced, and the added text after them when added to.
fn passage(
    passages: &Passages,
    which: &Passage,
    parts: Vec<Part>,
    issue: Option<&IssueId>,
) -> Vec<Part> {
    let mut parts = parts;
    for (how, text) in passages.changes(which, issue.map(ToString::to_string).as_deref()) {
        match how {
            Do::Withhold => parts.clear(),
            Do::Replace => {
                parts = vec![from_variant(&text)];
            }
            Do::Add => parts.push(from_variant(&text)),
        }
    }
    let name = which.name();
    let mut marked = Vec::with_capacity(parts.len() + 2);
    marked.push(Part::Opens(name.clone()));
    marked.extend(parts);
    marked.push(Part::Closes(name));
    marked
}

/// A variant's text as a paragraph of the brief, which gives way before what
/// the reader acts on when the brief is over its limit.
fn from_variant(text: &str) -> Part {
    Part::Cut(
        Rank::Project,
        crate::variants::paragraph(text),
        "[The rest of this variant's text is left out to hold this to 100 KiB.]\n\n".into(),
    )
}

/// The text of passage `which`, `text`, as a variant leaves it.
fn passage_text(
    passages: &Passages,
    which: &Passage,
    text: String,
    issue: Option<&IssueId>,
) -> Vec<Part> {
    passage(passages, which, vec![Part::Whole(text)], issue)
}

/// One of an issue's pull requests: the project, the code host's name for its
/// repository, the number there, its branch, and whether it has merged or a
/// person closed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pulled {
    /// The project.
    pub project: ProjectId,
    /// The code host's name for the repository.
    pub repo: String,
    /// The pull request's number.
    pub number: String,
    /// Whether it has merged.
    pub merged: bool,
    /// Its branch, once the code host has reported it.
    pub branch: Option<String>,
    /// Whether a person closed it without merging, so it takes no more pushes:
    /// the author reopens it or opens another in its repository.
    pub closed: bool,
    /// Whether its issue changes several repositories
    /// ([`crate::World::changes_several`]), the same for each of the issue's
    /// pull requests.
    pub several: bool,
}

/// Whether the issue of `pulls` changes several repositories.
fn several(pulls: &[Pulled]) -> bool {
    pulls.iter().any(|p| p.several)
}

/// An issue's pull requests, one per line, each with its branch when one is on
/// record.
fn pull_list(pulls: &[Pulled]) -> String {
    pulls
        .iter()
        .map(|p| {
            let branch = p
                .branch
                .as_ref()
                .map_or_else(String::new, |b| format!(", branch {b}"));
            let state = if p.merged {
                " (merged already)"
            } else if p.closed {
                " (closed without merging)"
            } else {
                ""
            };
            format!(
                "- {} ({}): pull request {}{branch}{state}\n",
                p.project, p.repo, p.number
            )
        })
        .collect()
}

/// What a reviewer and an arbiter are told to review: each of `pulls`, an
/// issue's pull requests, that is not closed, and that a pull request not
/// listed is no part of the change. Empty when there is none to list.
fn to_review(id: &IssueId, pulls: &[Pulled]) -> String {
    let listed: Vec<Pulled> = pulls.iter().filter(|p| !p.closed).cloned().collect();
    if listed.is_empty() {
        return String::new();
    }
    if several(pulls) {
        return format!(
            "It changes several repositories. Review every pull request listed here, in this order. \
             `temet-work change {id}` prints the change of each one that has not merged, in this \
             order, from the code host; `temet-work change {id} REPO`, with REPO one of the ids \
             listed, prints one of them. One marked merged already is on the default branch and is \
             not reviewed again. Your approve covers every one that has not merged, so approve only \
             when each of them holds. A pull request not listed is not part of the change:\n{}",
            pull_list(&listed)
        );
    }
    let which = match listed.len() {
        0 => return String::new(),
        1 => "Review the pull request listed here",
        _ => "It changes several repositories; review every pull request listed here",
    };
    format!(
        "{which}. A pull request not listed is not part of the change:\n{}",
        pull_list(&listed)
    )
}

/// How to check out `branch`: plain git, the same on every code host. A work
/// folder is a person's own checkout, so no remote is named.
fn switch_to(branch: &str) -> String {
    format!("git fetch, then git switch {branch}")
}

/// What a refiner, reviewer and arbiter are told about the folder they run in
/// and how they read: through temet-work's read commands, building and testing
/// nothing.
const LEAVE_THE_FOLDER: &str = "\
This folder is not yours: an author may be changing files in it or be given it while you work, and \
it may be on another issue's branch. Do not switch its branch or change any file in it. Make no \
checkout or clone of any repository, build nothing and run no tests: CI runs the checks on every \
pull request. temet-work prints what you read and changes nothing: temet-work show PROJECT PATH \
prints a file, or a folder's entries, at the head of the repository's default branch, and \
temet-work search PROJECT PATTERN prints each line that matches PATTERN (a regular expression, as \
grep -E takes it) as path:line:text. Add --at ISSUE to read at the head of that issue's pull \
request, or --at COMMIT to read at a commit.";

/// What a refiner, reviewer and arbiter are told about their folder when it is
/// a checkout of the project that its readers share ([`ReadersFolder::Checkout`]):
/// they read its files and use the project's tools, and change nothing.
const LEAVE_THE_CHECKOUT: &str = "\
This folder is a checkout of a recent head of the project's default branch, shared with the \
project's other readers. Read its files here, and use the project's tools and agents on them. Do not \
switch its branch, run no git command that changes it, and change or add no file in it. Make no other \
checkout or clone of any repository. Build nothing and run no tests: CI runs the checks on every pull \
request. temet-work show PROJECT PATH prints a file, or a folder's entries, at the latest head of the \
default branch, and temet-work search PROJECT PATTERN prints each line there that matches PATTERN (a \
regular expression, as grep -E takes it) as path:line:text. Add --at ISSUE to read at the head of that \
issue's pull request, or --at COMMIT to read at a commit.";

/// What a reader is told about its folder: [`LEAVE_THE_CHECKOUT`] in a checkout
/// its project's readers share, else [`LEAVE_THE_FOLDER`].
fn leave_the_folder(reads: &ReadersFolder) -> &'static str {
    match reads {
        ReadersFolder::Checkout(_) => LEAVE_THE_CHECKOUT,
        ReadersFolder::Empty => LEAVE_THE_FOLDER,
    }
}

/// What an author is told about making its change, and the end of its brief: the
/// `ready` command for `issue`. An author is given each pull request it has with
/// its branch, and opens one only in a repository that has none open.
fn authors_work(issue: &IssueId, held: &[Held], pulls: &[Pulled]) -> (String, String) {
    let several = held.len() > 1;
    let folders = if several {
        let list: String = held
            .iter()
            .map(|h| format!("- {} ({}): {}\n", h.project, h.repo, h.path))
            .collect();
        format!(
            "This change spans several repositories. You hold a folder in each; you start in the first:\n{list}"
        )
    } else {
        String::new()
    };
    let lacking: Vec<&Held> = held
        .iter()
        .filter(|h| !pulls.iter().any(|p| p.project == h.project))
        .collect();
    let closed: Vec<&Pulled> = pulls.iter().filter(|p| p.closed).collect();
    let open: Vec<&Pulled> = pulls.iter().filter(|p| !p.merged && !p.closed).collect();
    let mut needs: Vec<&ProjectId> = held
        .iter()
        .map(|h| &h.project)
        .filter(|h| !pulls.iter().any(|p| &p.project == *h && !p.closed))
        .collect();
    for p in &closed {
        if !needs.contains(&&p.project) {
            needs.push(&p.project);
        }
    }
    let several_repos = several || pulls.len() > 1;
    let numbers = if several_repos {
        needs
            .iter()
            .map(|p| format!(" {p}=<pull request number>"))
            .collect()
    } else if pulls.is_empty() || !needs.is_empty() {
        " <pull request number>".to_string()
    } else {
        String::new()
    };
    if pulls.is_empty() {
        let open = if several {
            "Make the branch and open the pull requests yourself: use the same branch name in every repository \
             and open one pull request in each.\n"
        } else {
            ""
        };
        return (
            format!(" Make a branch, change the code and open a pull request.\n{folders}{open}"),
            format!(
                "When the pull request is open and every check holds, run: temet-work ready {issue}{numbers}"
            ),
        );
    }
    let has = if pulls.len() > 1 {
        "pull requests"
    } else {
        "a pull request"
    };
    let switches: Vec<String> = open
        .iter()
        .filter_map(|p| {
            let branch = p.branch.as_ref()?;
            Some(if several_repos {
                format!("in the folder of {}, {}", p.project, switch_to(branch))
            } else {
                switch_to(branch)
            })
        })
        .collect();
    let checkout = match switches.as_slice() {
        [] => String::new(),
        [one] if !several_repos => format!("Check out its branch first: {one}."),
        _ => format!("Check out each branch first: {}.", switches.join("; ")),
    };
    let marked: Vec<&str> = [
        (pulls.iter().any(|p| p.merged), "(merged already)"),
        (!closed.is_empty(), "(closed without merging)"),
    ]
    .into_iter()
    .filter_map(|(any, mark)| any.then_some(mark))
    .collect();
    let push = match (open.len(), marked.is_empty(), pulls.len()) {
        (0, ..) if !closed.is_empty() => String::new(),
        (_, true, 1) => "Push your fixes to that pull request's branch.".to_string(),
        (_, true, _) => "Push your fixes to each pull request's branch.".to_string(),
        (_, false, _) => format!(
            "Push your fixes to the branch of each one not marked {}.",
            marked.join(" or ")
        ),
    };
    let kept: Vec<String> = pulls
        .iter()
        .filter(|p| !p.closed)
        .map(|p| p.project.to_string())
        .collect();
    let no_other = if !closed.is_empty() {
        if kept.is_empty() {
            String::new()
        } else {
            format!("Do not open another pull request in {}.", kept.join(", "))
        }
    } else if lacking.is_empty() {
        "Do not open another pull request.".to_string()
    } else {
        "Do not open another pull request in a repository that has one, merged or not.".to_string()
    };
    let said: Vec<&str> = [checkout.as_str(), push.as_str(), no_other.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let said = if said.is_empty() {
        String::new()
    } else {
        format!("{}\n", said.join(" "))
    };
    let reopen: String = closed
        .iter()
        .map(|p| {
            let there = if several_repos {
                format!(" in {}", p.project)
            } else {
                String::new()
            };
            let start = p.branch.as_ref().map_or_else(String::new, |b| {
                let folder = if several_repos {
                    format!("in the folder of {}, ", p.project)
                } else {
                    String::new()
                };
                format!(
                    " If its branch still exists, a new one can start from it: {folder}{}.",
                    switch_to(b)
                )
            });
            format!(
                "Pull request {}{there} was closed without merging: reopen it if its branch still \
                 exists, or open a new pull request{there}.{start}\n",
                p.number
            )
        })
        .collect();
    let open_new = if lacking.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = lacking
            .iter()
            .map(|h| format!("{} ({})", h.project, h.repo))
            .collect();
        format!(
            "Open a pull request only where the issue has none yet: {}. Use the same branch name there \
             as in the other repositories.\n",
            list.join(", ")
        )
    };
    let when = if open.is_empty() && !closed.is_empty() {
        "When the pull request is open and every check holds"
    } else {
        "When your fixes are pushed and every check holds"
    };
    (
        format!(
            "\n{folders}The issue already has {has}:\n{list}{said}{reopen}{open_new}",
            list = pull_list(pulls)
        ),
        format!("{when}, run: temet-work ready {issue}{numbers}"),
    )
}

/// How an investigator reads each repository: through temet-work's read
/// commands at the head of its default branch, as the other readers do, never
/// in a checkout of its own.
const INVESTIGATOR_READS: &str = "Read each repository's docs and code at the head of its \
default branch with temet-work show and temet-work search, not as the files in a checkout stand: \
temet-work show PROJECT PATH prints a file, or a folder's entries, and temet-work search PROJECT \
PATTERN prints each line that matches PATTERN (a regular expression, as grep -E takes it) as \
path:line:text. There PROJECT is a project above or one of an area's repositories. Make no \
checkout or clone of any repository, build nothing and run no tests.";

/// How an investigator reads when its folder is a checkout of `project` that
/// the project's readers share: that project's files here, and each other
/// repository through temet-work's read commands.
fn investigator_reads_here(project: &ProjectId) -> String {
    format!(
        "This folder is a checkout of a recent head of {project}'s default branch, shared with its \
         other readers. Read {project}'s docs and code here, and use its tools and agents on them. Read \
         the other repositories at the head of their default branches with temet-work show and \
         temet-work search: temet-work show PROJECT PATH prints a file, or a folder's entries, and \
         temet-work search PROJECT PATTERN prints each line that matches PATTERN (a regular \
         expression, as grep -E takes it) as path:line:text. There PROJECT is a project above or \
         one of an area's repositories. Do not switch this folder's branch, and change or add no \
         file in it. Make no other checkout or clone of any repository, build nothing and run no \
         tests."
    )
}

/// What a refiner's plain `model` becomes (`docs/settings.md`, "A model belongs
/// to a runtime").
const PLAIN_MODEL: &str = "A plain model is recorded for the runtime the issue's author runs, \
its group's agent's, as model.<that runtime>, when you write it, and is refused when that runtime \
does not take it; model.<runtime> names the runtime a model is for. An effort, such as effort: \
high, is the author's too, and is refused when its runtime takes no such effort.";

/// Sends an agent to the issue's own text, which its brief does not carry.
fn read_the_issue(issue: &IssueId) -> String {
    format!(
        "Read the issue's own text: run temet-work issue {issue}, which prints the issue's text \
         from its tracker."
    )
}

/// Where a reviewer and an arbiter read the issue the change is for.
fn hold_to_the_issue(issue: &IssueId) -> String {
    read_the_issue(issue)
}

/// When and how a refiner, author or reviewer records a choice on `issue`. The
/// arbiter's choice is its ruling, already a decision, and an investigator's
/// work is the issues it files, so neither hears this.
fn record_choices(issue: &IssueId) -> String {
    format!(
        "When you choose between options a person might weigh differently, such as an approach, a \
         dependency or a scope cut, record the choice; not every step is one. Run:\n\
         temet-work choose {issue} --question \"<what you decided>\" --option \"<one option>\" \
         --option \"<another>\" --took \"<the option you took, as written>\" --why \"<why>\" \
         --cost low|medium|high\n\
         The cost is what overturning it would cost: low when nothing done is thrown away, medium \
         when some work is done again, high when the loop cannot take back what it led to. Its \
         point is the issue's merge, after which overturning it costs more. A person may overturn \
         it later. Recording it does not stop you: carry on with your work at once.\n"
    )
}

/// When and how an agent of `role` on `issue` records notes: what the next
/// agent of its step, a reviewer or an arbiter reads instead of a file on one
/// machine. An investigator works on no issue, so it hears none of this.
fn recording_notes(issue: &IssueId, role: Role) -> Vec<Part> {
    let result = match role {
        Role::Refiner => {
            "a result when your plan is written, before you send it, with what you looked at and \
             why the plan is as it is"
        }
        Role::Author => {
            "a result when your change is ready, before you run temet-work ready, with what you \
             changed and what you left out"
        }
        Role::Reviewer => {
            "a result when your verdict is decided, before you send it, with what you checked and \
             how"
        }
        Role::Arbiter => {
            "a result when your ruling is decided, before you send it, with what decided it"
        }
        Role::Investigator | Role::Analyst => return Vec::new(),
    };
    vec![Part::Whole(format!(
        "Record what you learn on {issue} as notes, which reach whoever works on it next on any \
         machine: {result}; a finding when you find something the next agent should know; tried \
         when you drop an approach, saying why; and a handoff saying where the work stands before \
         your session stops, as when you are reminded that the issue still waits on you. Keep them \
         in notes, not in files: a file in this folder stays on this machine. Run, with the text \
         on standard input:\n\
         temet-work note {issue} --kind result|finding|tried|handoff - <<'NOTE'\n\
         <the note>\n\
         NOTE\n"
    ))]
}

/// How an agent of `role` on `issue` works with the issue's other agents: the
/// `tell` command that reaches them, and when to use it. An investigator works
/// on no issue, so it hears none of this.
fn working_together(issue: &IssueId, role: Role) -> Vec<Part> {
    let others: Vec<&str> = [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter]
        .into_iter()
        .filter(|r| *r != role)
        .map(Role::name)
        .collect();
    if role == Role::Investigator {
        return Vec::new();
    }
    vec![Part::Whole(format!(
        "You are the {me} of {issue}. Its {others} are the other agents of this issue, and you work on it together. Agents of other issues \
         and the project's other sessions are not part of it. To reach another agent of this \
         issue, run, with the message on standard input:\n\
         temet-work tell {issue} ROLE - <<'TELL'\n\
         <the message>\n\
         TELL\n\
         Replace ROLE with one of: {roles}.\n\
         For a numbered reply from another refiner, author or reviewer on this issue, run \
         temet-work ask {issue} ROLE - with the question on standard input. Reply with \
         temet-work answer {issue} N - and read the exchange with temet-work questions {issue}.\n\
         It reaches that agent once its turn ends; an agent of the role that has ended is resumed, \
         in its own session, with the message. A message moves no stage.\n\
         Your step command still moves the stage, and a finding that changes the work still goes \
         in a note.\n",
        me = role.name(),
        others = others.join(", "),
        roles = others.join(", "),
    ))]
}

/// How an issue's agents find activity and handoffs beyond their brief.
fn reading_thread(issue: &IssueId, role: Role) -> Vec<Part> {
    if role == Role::Investigator {
        return Vec::new();
    }
    vec![Part::Whole(format!(
        "Read `temet-work thread {issue}` before continuing work. It shows this issue's recorded \
             activity; follow its next-page command when needed. Read `temet-work notes {issue}` \
             once for full findings, results, attempted approaches and handoffs. Its last line gives \
             `--after N`; later, read only the notes written since with `temet-work notes {issue} \
             --after N`, taking N from the last read's last line, instead of reading every note \
             again. Continue from that work and record new findings and unfinished work with the \
             note commands below.\n"
    ))]
}

/// `parts` of a brief for `role` on `issue` with, before the command they end
/// with, how to record notes and the notes `heard` the role needs.
fn with_notes(
    mut parts: Vec<Part>,
    issue: &IssueId,
    role: Role,
    heard: &[Note],
    passages: &Passages,
    handover: Option<&str>,
) -> Vec<Part> {
    let at = match parts.last() {
        Some(Part::Command(_)) => parts.len() - 1,
        _ => parts.len(),
    };
    let mut added = working_together(issue, role);
    added.extend(reading_thread(issue, role));
    let how = recording_notes(issue, role);
    if !how.is_empty() {
        added.extend(passage(passages, &Passage::Notes, how, Some(issue)));
    }
    let heard = issue_notes_part(
        issue,
        heard,
        "Notes earlier agents wrote on it, a handoff of your role first",
    );
    added.extend(passage(passages, &Passage::Heard, heard, Some(issue)));
    added.extend(handover.map(|text| Part::Whole(format!("{text}\n"))));
    parts.splice(at..at, added);
    parts
}

/// Said after a note a brief or a message cuts short.
fn note_pointer(issue: &IssueId) -> String {
    format!(" (cut here; temet-work notes {issue} prints it whole)")
}

/// `notes` on `issue` as part of a brief or a message, under `heading`: each
/// cut at [`fit::ITEM_CHARS`] characters, the latest that fit kept and the rest
/// counted on a line. Nothing when there are none.
pub(crate) fn issue_notes_part(issue: &IssueId, notes: &[Note], heading: &str) -> Vec<Part> {
    if notes.is_empty() {
        return Vec::new();
    }
    let pointer = note_pointer(issue);
    let mut sources = Vec::new();
    let entries = notes
        .iter()
        .map(|n| {
            let by =
                n.by.as_ref()
                    .map_or_else(|| "a person or client".to_string(), ToString::to_string);
            let round = n.round.map_or_else(String::new, |r| format!(", round {r}"));
            let mark = format!("- {} by {by}{round}: ", n.kind.name());
            let start = mark.len();
            let row = entry(mark, &n.text, &pointer);
            sources.push(
                matches!(
                    n.kind,
                    crate::model::NoteKind::Result | crate::model::NoteKind::Finding
                )
                .then(|| crate::prompt::ResultRead {
                    note: n.id.clone(),
                    producer: n.step,
                    bytes: start..row(usize::MAX).len() - 1,
                }),
            );
            row
        })
        .collect();
    let id = issue.clone();
    vec![
        Part::Whole(format!("{heading}:\n")),
        Part::Sources(sources),
        Part::latest(Rank::Notes, entries, move |left: Range<usize>| {
            let notes = if left.len() == 1 {
                "note is"
            } else {
                "notes are"
            };
            format!(
                "{} earlier {notes} left out here; temet-work notes {id} prints every one.\n",
                left.len()
            )
        }),
    ]
}

/// Writes the brief for an agent of `role` on `issue`, run in `place`, ending with the kept `rules`
/// and held to `fit::LIMIT` bytes. `source` is the tracker's name for where the issue comes from,
/// `repos` its area's repositories, and `pulls` the issue's pull requests in the order they merge.
pub fn write(
    role: Role,
    issue: &Issue,
    source: Option<&str>,
    repos: &[ProjectId],
    place: Workplace,
    pulls: &[Pulled],
    rules: &[String],
) -> Brief {
    written(role, issue, source, repos, place, pulls, rules).0
}

/// [`write`], with where each passage of the brief's task lies in it, in the
/// order the passages start.
pub fn written(
    role: Role,
    issue: &Issue,
    source: Option<&str>,
    repos: &[ProjectId],
    place: Workplace,
    pulls: &[Pulled],
    rules: &[String],
) -> (Brief, Vec<crate::variants::Span>) {
    let (brief, prompt) = stage(
        role,
        issue,
        source,
        repos,
        place,
        pulls,
        rules,
        (Vec::new(), fit::LIMIT),
    );
    (brief, prompt.spans)
}

pub(crate) fn discussion(
    role: Role,
    issue: &Issue,
    stage: &str,
    source: Option<&str>,
    folder: Option<PathBuf>,
    reads: ReadersFolder,
    limit: usize,
) -> (Brief, crate::prompt::Prompt) {
    let id = &issue.id;
    let closure = if issue.has_merged || !issue.merged.is_empty() {
        "merged"
    } else if issue.closed_by_loop && issue.selection.closing.is_some() {
        "closed with the finding that nothing changes"
    } else if issue.closed_by_loop {
        "closed by the loop"
    } else {
        "closed"
    };
    let context = match reads {
        ReadersFolder::Empty => "The readers folder has no checkout.".to_owned(),
        ReadersFolder::Checkout(p) => {
            format!("The shared readers checkout of {p} may differ from the code at closure.")
        }
    };
    let mut text = format!(
        "{MARKER} Discuss {id} ({closure}) with the person at stage {stage}. Wait for their questions. Leave files, the tracker and workflow unchanged.\n{context}\nRead history with temet-work issue {id}, temet-work thread {id} and temet-work notes {id}.\n"
    );
    let short = |s: &str| s.chars().take(240).collect::<String>();
    text.push_str(&format!(
        "{} ({})",
        short(&issue.title),
        short(source.unwrap_or("tracker"))
    ));
    for (project, pull) in issue.pulls.iter().take(4) {
        text.push_str(&format!("\nPull {project} {}", short(pull)));
    }
    for check in issue.plan.iter().flat_map(|p| &p.checks).take(4) {
        text.push_str(&format!("\nPlan check: {}", short(&check.done_when)));
    }
    let prompt = fit::layout(vec![Part::Whole(text)], limit);
    session_brief(role, issue, folder, prompt)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn stage(
    role: Role,
    issue: &Issue,
    source: Option<&str>,
    repos: &[ProjectId],
    place: Workplace,
    pulls: &[Pulled],
    rules: &[String],
    context: (Vec<Part>, usize),
) -> (Brief, crate::prompt::Prompt) {
    let Workplace {
        folder,
        reads,
        held,
        notes,
        issue_notes,
        passages,
        handover,
        ..
    } = place;
    let parts = with_notes(
        role_parts(role, issue, source, repos, &held, &reads, pulls, &passages),
        &issue.id,
        role,
        &issue_notes,
        &passages,
        handover.as_deref(),
    );
    let mut parts = rule_parts(parts, &notes, rules, &passages, Some(&issue.id), context.0);
    parts.insert(0, Part::Whole(format!("{MARKER} ")));
    let prompt = fit::layout(parts, context.1);
    session_brief(role, issue, folder, prompt)
}

fn session_brief(
    role: Role,
    issue: &Issue,
    folder: Option<PathBuf>,
    prompt: crate::prompt::Prompt,
) -> (Brief, crate::prompt::Prompt) {
    let task = prompt.text();
    let brief = Brief {
        role,
        issue: Some(issue.id.clone()),
        task,
        runtime: None,
        model: None,
        effort: None,
        permission: builtin_permission(),
        folder,
        session_id: None,
        compact_at: None,
        subagent_model: None,
        sandbox: None,
    };
    (brief, prompt)
}

/// The rules a brief carries besides its role's own text.
pub struct Rules<'a> {
    /// Each repository's own rules for the role, from the files its
    /// `[briefs]` names, under the repository's name.
    pub own: &'a [(ProjectId, String)],
    /// The rules kept from overturned decisions, which end every brief.
    pub kept: &'a [String],
    /// The notes on the issue the role needs ([`Workplace::issue_notes`]).
    pub heard: &'a [Note],
}

/// What a running reader a person moved onto `issue` is sent: `line`, then the
/// brief a fresh agent of `role` there would start with in a folder `reads`
/// describes, held to `fit::LIMIT` bytes.
#[allow(
    clippy::too_many_arguments,
    reason = "each is a different fact of the brief, as `write` takes them, and a struct for one caller adds nothing"
)]
pub fn moved(
    line: &str,
    role: Role,
    issue: &Issue,
    source: Option<&str>,
    repos: &[ProjectId],
    reads: &ReadersFolder,
    pulls: &[Pulled],
    rules: &Rules,
) -> String {
    moved_prompt(
        line,
        role,
        issue,
        source,
        repos,
        reads,
        pulls,
        rules,
        (Vec::new(), fit::LIMIT),
    )
    .text()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn moved_prompt(
    line: &str,
    role: Role,
    issue: &Issue,
    source: Option<&str>,
    repos: &[ProjectId],
    reads: &ReadersFolder,
    pulls: &[Pulled],
    rules: &Rules,
    context: (Vec<Part>, usize),
) -> crate::prompt::Prompt {
    let mut parts = vec![Part::Whole(line.to_string())];
    let none = Passages::default();
    parts.extend(role_parts(
        role,
        issue,
        source,
        repos,
        &[],
        reads,
        pulls,
        &none,
    ));
    let mut parts = rule_parts(
        with_notes(parts, &issue.id, role, rules.heard, &none, None),
        rules.own,
        rules.kept,
        &none,
        Some(&issue.id),
        context.0,
    );
    parts.insert(0, Part::Whole(format!("{MARKER} ")));
    fit::layout(parts, context.1)
}

/// What an agent of `role` on `issue` is told when it carries on the session of
/// `from`, whose program was lost: its first prompt in that session, which
/// already holds its brief and its work so far.
pub fn resume_message(role: Role, issue: &IssueId, from: &crate::ids::AgentId) -> String {
    marked(format_args!(
        "Your program was lost (as to a reboot, a signal or the terminal server stopping) and \
         has been started again in this same session. You are still the {role} of {issue}, \
         now in place of {from}. Carry on from where you were: check what you had done (the \
         files, the branch, the pull request) before you go on. `temet-work issue {issue}` \
         prints the issue and its state again. Read `temet-work thread {issue}` and \
         `temet-work notes {issue} --after N`, with the N the last notes you read ended with, \
         or `temet-work notes {issue}` when you have no N, for activity and handoffs recorded \
         since your last turn.",
        role = role.name(),
    ))
}

/// What an agent of `role` on `issue` is told when it carries on the session of
/// `from`, which ended for another reason than a lost program: its first prompt
/// in that session.
pub fn resume_after_end(role: Role, issue: &IssueId, from: &crate::ids::AgentId) -> String {
    marked(format_args!(
        "Your session ended and has been started again. You are still the {role} of {issue}, now \
         in place of {from}. Carry on from where you were: check what you had done (the files, \
         the branch, the pull request) before you go on. `temet-work issue {issue}` prints the \
         issue and its state again. Read `temet-work thread {issue}` and \
         `temet-work notes {issue} --after N`, with the N the last notes you read ended with, \
         or `temet-work notes {issue}` when you have no N, for activity and handoffs recorded \
         since your last turn.",
        role = role.name(),
    ))
}

/// What an ended agent is told when a person starts its session again.
pub fn resumed_by_person(role: Role, issue: &IssueId, from: &crate::ids::AgentId) -> String {
    marked(format_args!(
        "A person started your session again. You are the {role} of {issue}, now in place of \
         {from}. Carry on from where you were and answer what the person asks. Read \
         `temet-work thread {issue}` and `temet-work notes {issue} --after N`, with the N \
         the last notes you read ended with, or `temet-work notes {issue}` when you have no N.",
        role = role.name(),
    ))
}

/// What a message from another agent of its issue (`temet-work tell`) looks
/// like when it reaches an agent: headed with the sender's role and id, and
/// followed by the command that answers it.
pub fn told(message: &crate::model::Message) -> String {
    let issue = &message.issue;
    if let Some(peer) = message.peer {
        let sender = format!("{} ({})", message.from, message.from_role.name());
        let body = &message.text;
        return match peer {
            crate::model::PeerMessage::Question(n) => format!(
                "Question {n} on {issue} from {sender}:\n{body}\nReply this turn with your answer on standard input:\ntemet-work answer {issue} {n} -"
            ),
            crate::model::PeerMessage::Answer(n) => {
                format!("Answer to question {n} on {issue} from {sender}:\n{body}")
            }
        };
    }
    if message.change.is_some() {
        return format!("Result change {} on {issue}\n{}", message.n, message.text);
    }

    if !asks_answer(&message.text) {
        return format!(
            "Message {n} on {issue} from {from}, its {role}, which asks for no answer:\n{text}",
            n = message.n,
            from = message.from,
            role = message.from_role.name(),
            text = message.text,
        );
    }
    format!(
        "Message {n} on {issue} from {from}, its {role}:\n{text}\n\
         Answer it before you go on with your own work, with the answer on standard input:\n\
         temet-work tell {issue} {role} - <<'TELL'\n<your answer>\nTELL",
        n = message.n,
        from = message.from,
        role = message.from_role.name(),
        text = message.text,
    )
}

/// How an arbiter's ruling sent to the issue's running agents begins.
pub const RULING: &str = "The arbiter's ruling on ";

/// Whether a message of `text` asks its reader for an answer: all but a ruling
/// ([`RULING`]) and one whose first word is ok or done, in any case.
pub fn asks_answer(text: &str) -> bool {
    let first = text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_end_matches(|c: char| c.is_ascii_punctuation())
        .to_ascii_lowercase();
    !(text.starts_with(RULING) || first == "ok" || first == "done")
}

/// [`told`] as it reaches an agent of `issue` now: an author whose issue is in
/// review hears too how it answers a reviewer's point that shows the work must
/// change.
pub fn told_on(issue: &Issue, message: &crate::model::Message) -> String {
    let text = told(message);
    if message.peer.is_none()
        && message.change.is_none()
        && message.to == Role::Author
        && matches!(issue.stage, crate::model::Stage::InReview { .. })
    {
        marked(format_args!("{text}\n{}", in_review_author(&issue.id)))
    } else {
        marked(text)
    }
}

/// What an author whose issue is in review does when a reviewer's point shows
/// the work must change: it pushes the change to the pull request and runs no
/// `ready`.
fn in_review_author(issue: &IssueId) -> String {
    format!(
        "{issue} is in review. When a reviewer's point shows the work must change, change it now: \
         commit and push to the pull request, then tell the reviewer what changed, by point \
         (temet-work tell {issue} reviewer -). Do not run temet-work ready: the issue is already \
         in review, and its reviewer judges the commit once you push it."
    )
}

/// The first prompt of the session of `role`'s last agent on `issue`, resumed
/// to hear `messages` from the issue's other agents while its stage needs no
/// agent of that role ([`crate::World::call_resume`]).
pub fn called(role: Role, issue: &Issue, messages: &[&crate::model::Message]) -> String {
    let id = &issue.id;
    if let [m] = messages
        && m.change.is_some()
    {
        return marked(told(m));
    }
    let mut text = if messages.first().is_some_and(|m| m.peer.is_some()) {
        format!(
            "Your session resumed as the {} of {id}. Read the message below. Your session ends after this turn if no other message waits for you.",
            role.name()
        )
    } else if role == Role::Author && matches!(issue.stage, crate::model::Stage::InReview { .. }) {
        format!(
            "Your session has been started again so you can answer another agent of {id}. You \
             are its author: answer what follows, then stop and wait. Your session ends once \
             your turn is over and no other message waits for you. {}",
            in_review_author(id)
        )
    } else {
        format!(
            "Your session has been started again so you can answer another agent of {id}. You \
             are its {role}, and its stage needs nothing more of you: answer what follows, then \
             stop and wait. Your session ends once your turn is over and no other message waits \
             for you.",
            role = role.name(),
        )
    };
    for m in messages {
        text.push_str("\n\n");
        text.push_str(&told(m));
    }
    marked(text)
}

/// The parts of the brief for an agent of `role` on `issue`, before the
/// [`STOP`] paragraph and the kept rules ([`with_rules`]). `reads` is what a
/// reader's folder is.
#[allow(
    clippy::too_many_arguments,
    reason = "each is a different fact of the brief, as `write` takes them"
)]
fn role_parts(
    role: Role,
    issue: &Issue,
    source: Option<&str>,
    repos: &[ProjectId],
    held: &[Held],
    reads: &ReadersFolder,
    pulls: &[Pulled],
    passages: &Passages,
) -> Vec<Part> {
    let id = &issue.id;
    let source = source.map_or_else(
        || format!("issue {} of project {}", id.key, id.project),
        |name| format!("issue {} of {name} in its tracker", id.key),
    );
    let area_note = if repos.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = repos.iter().map(ToString::to_string).collect();
        format!(
            "It belongs to an area whose repositories are: {}. Under checks, add repos: the ones \
             the change needs, in the order they should merge.\n",
            list.join(", ")
        )
    };
    let area_read = if repos.is_empty() {
        format!(" PROJECT is {}.", id.project)
    } else {
        " Do this for each of the area's repositories the change may touch, naming it as PROJECT."
            .to_string()
    };
    let pointer = cut_pointer(id);
    let mut fixes = Vec::new();
    if !issue.fix.is_empty() {
        fixes.push(Part::Whole(if issue.fixing_in_review() {
            "It is in review, and CI failed on the commit pushed to it during the review. Fix \
             these first:\n"
                .into()
        } else {
            "Earlier work on it came back with these to fix first:\n".into()
        }));
        fixes.push(list(id, &issue.fix, false, TO_FIX, &pointer));
        if let Some(block) = issue.block_to_answer() {
            fixes.push(Part::Whole(format!(
                "Your ready answers review round {}, so it takes one reply for each of that \
                 round's points, in this order, {SAYING}:\n",
                block.round,
            )));
            fixes.push(list(id, &block.points, true, POINTS, &pointer));
        }
    }
    let replies = issue.block_to_answer().map_or_else(String::new, |block| {
        format!(" {}", reply_flags(block.points.len()))
    });
    let (work, ready) = authors_work(id, held, pulls);
    let ready = if issue.fixing_in_review() {
        push_in_review(id)
    } else {
        ready
    };
    let to_review = to_review(id, pulls);
    match role {
        Role::Refiner => {
            let mut parts = vec![Part::Whole(match reads {
                ReadersFolder::Empty => format!(
                    "Refine {id}: {title}. It is {source}.\n\
                     {LEAVE_THE_FOLDER}\n{area_note}Read the issue. Read the code it touches at the \
                     head of the repository's default branch with temet-work show and temet-work \
                     search, not as the files in this folder stand.{area_read} Change no file here.\n",
                    title = issue.title,
                ),
                ReadersFolder::Checkout(here) => format!(
                    "Refine {id}: {title}. It is {source}.\n\
                     {LEAVE_THE_CHECKOUT}\n{area_note}Read the issue. Read the code it touches in \
                     this folder, which holds a recent head of {here}'s default branch.{area_read} \
                     Change no file here.\n",
                    title = issue.title,
                    area_read = if repos.is_empty() {
                        String::new()
                    } else {
                        " Read the area's other repositories it may touch with temet-work show and \
                         temet-work search, naming each as PROJECT."
                            .to_string()
                    },
                ),
            })];
            if !issue.fix.is_empty() {
                parts.extend(fixes);
            }
            if let Some(plan) = &issue.plan {
                parts.push(Part::Whole(
                    "It was refined before. The plan yours replaces had these checks:\n".into(),
                ));
                parts.push(checks(issue, false, &pointer));
                parts.extend(finding(
                    issue,
                    "It changed nothing (change: none), with this finding:\n",
                ));
                if !plan.labels.is_empty()
                    || !plan.functions.is_empty()
                    || !plan.depends_on.is_empty()
                {
                    parts.push(Part::Whole(format!(
                        "Prior labels: {}\nPrior functions: {}\nPrior depends_on: {}\n",
                        plan.labels.join(", "),
                        plan.functions.join(", "),
                        plan.depends_on
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )));
                }
            }
            parts.extend(person_checks(
                issue,
                "The person's checks, each a point your plan must hold:\n",
                &pointer,
            ));
            parts.extend(passage_text(
                passages,
                &Passage::Choices,
                record_choices(id),
                Some(id),
            ));
            parts.push(Part::Command(format!(
                "Give the complete lists in the plan, for example labels: [lamps], functions: [light_lamp], \
                 depends_on: [7, klatch#12]. Use exact function names. Each plan replaces all three lists. \
                 An omitted list is empty.\n\
                 To file a piece of {id}: temet-work file {project} TITLE BODY --part-of {id} \
                 [--depends-on ISSUE]..., with BODY - taking standard input. Submit the parent \
                 plan after all pieces are filed. It waits without an author and closes when its \
                 pieces are done.\n",
                project = id.project
            )));
            parts.push(Part::Command(format!(
                "Then send the plan, one entry per check, as YAML on standard input:\n\
                 temet-work plan {id} - <<'PLAN'\n\
                 checks:\n  - done_when: one outcome a person can observe\n    proven_by: the command, test or page that shows it\n\
                 PLAN\n\
                 To propose stages with the plan, send one document like this instead.\n\
                 temet-work plan {id} --stages - <<'PLAN'\n\
                 checks:\n  - done_when: the clock strikes on time\n    proven_by: listening at noon\n\
                 stages:\n  - name: plan\n  - name: implement\n    checkout: worktree\n    brief: Mend the clock at Pseudopolis Yard\n\
                 PLAN\n\
                 If the workflow changed, check the new stages before revising the plan. A person’s stages \
                 stay in place until they clear them. Submit a plain plan to keep those stages.\n\
                 When the issue is a fix, add bug_test: beside checks:, the shell command that runs only the \
                 test that shows the bug, in the first repository's work folder, such as \
                 bug_test: cargo nextest run -p watch rota_rings_at_midnight. Before each review round the \
                 daemon runs it at the merge base and at the head, and tells the reviewer whether it fails \
                 without the fix and passes with it.\n\
                 When nothing needs to change, add change: none and the finding beside checks:\n\
                 change: none\n\
                 finding: |\n  Why nothing changes, in Markdown.\n\
                 The plan review judges the finding. Approved, it is posted on the issue as it \
                 stands and the issue is closed, with no author, branch or pull request.\n\
                 A settings: map beside checks: sets the author's effort, such as effort: low, or a model \
                 its runtime takes; they are recorded as yours and a person can overturn them. \
                 A model you set is the author's only: the models of reviewers, arbiters and refiners are \
                 a person's to set. \
                 {PLAIN_MODEL} \
                 Only a person sets {persons}: a plan that names one is refused.",
                persons = only_a_persons().join(", "),
            )));
            parts
        }
        Role::Author => {
            let mut parts = vec![Part::Whole(format!(
                "Work on {id}: {title}. It is {source}.\n\
                 {read}\n\
                 This folder is yours until the change merges.{work}",
                title = issue.title,
                read = read_the_issue(id),
            ))];
            parts.extend(fixes);
            parts.extend(passage_text(
                passages,
                &Passage::Choices,
                record_choices(id),
                Some(id),
            ));
            parts.push(Part::Whole(
                "The plan's checks, each to hold before you finish:\n".into(),
            ));
            parts.push(checks(issue, false, &pointer));
            parts.extend(person_checks(
                issue,
                "The person's checks, each to hold too:\n",
                &pointer,
            ));
            parts.push(Part::Command(format!("{ready}{replies}")));
            parts
        }
        Role::Reviewer => {
            if issue.active_review().is_some_and(|rev| rev.pre_worktree) {
                let stage_name = issue
                    .active_review()
                    .map_or("plan-review", |r| r.stage.as_str());
                let round = issue.active_review().map_or(1, |r| r.round);
                let source_line = issue
                    .active_review()
                    .and_then(|r| r.source_note.as_deref())
                    .map_or_else(String::new, |n| format!("The plan's result note is {n}.\n"));
                let mut parts = vec![Part::Whole(format!(
                    "Review the plan for {id} ({stage_name}, round {round}): {title}. It is \
                     {source}.\n{source_line}",
                    title = issue.title,
                ))];
                if !issue.fix.is_empty() {
                    parts.push(Part::Whole(
                        "Points sent back to this review stage:\n".into(),
                    ));
                    parts.push(list(id, &issue.fix, false, TO_FIX, &pointer));
                }
                parts.extend(finding(issue, FINDING_JUDGED));
                parts.push(Part::Whole("The plan's checks:\n".into()));
                parts.push(checks(issue, false, &pointer));
                parts.extend(person_checks(issue, "The person's checks:\n", &pointer));
                parts.extend(passage_text(
                    passages,
                    &Passage::Review,
                    format!(
                        "{leave}\n{hold}\n",
                        leave = leave_the_folder(reads),
                        hold = hold_to_the_issue(id),
                    ),
                    Some(id),
                ));
                parts.extend(passage_text(
                    passages,
                    &Passage::Choices,
                    record_choices(id),
                    Some(id),
                ));
                parts.push(Part::Command(format!(
                    "When the plan holds, run: temet-work review {id} approve\n\
                     When it needs revision, run: temet-work review {id} block \"<point>\" ..."
                )));
                return parts;
            }
            let round = under_review(issue);
            let mut parts = vec![Part::Whole(format!(
                "Review the pull request for {id}: {title}. It is {source}.\n{to_review}",
                title = issue.title,
            ))];
            parts.extend(to_judge(issue, round, &pointer));
            parts.extend(person_checks(issue, "The person's checks:\n", &pointer));
            parts.push(Part::Whole(checks_may_run(id)));
            parts.extend(passage_text(
                passages,
                &Passage::Review,
                format!(
                    "{leave}\n\
                     temet-work change {id} prints each \
                     open pull request whole, from where its branch left the default branch, and with \
                     --by-commit each commit with its id and message. Read a file as the pull request has \
                     it with temet-work show PROJECT PATH --at {id}, and search there with temet-work \
                     search PROJECT PATTERN --at {id}. temet-work ci {id} prints each check's state and \
                     the output of each failing one: its result shows whether the tests pass, so judge \
                     the code and its tests by reading them, and do not run them again.\n\
                     {hold}\n",
                    leave = leave_the_folder(reads),
                    hold = hold_to_the_issue(id),
                ),
                Some(id),
            ));
            parts.extend(passage_text(
                passages,
                &Passage::Choices,
                record_choices(id),
                Some(id),
            ));
            parts.push(Part::Command(how_to_judge(
                issue,
                round,
                "<what to fix>",
                several(pulls),
            )));
            parts
        }
        Role::Arbiter => {
            let review = matches!(issue.stage, crate::model::Stage::Arbitration { .. })
                || issue.open_question().is_none();
            if review && issue.active_review().is_some_and(|rev| rev.pre_worktree) {
                let stage_name = issue
                    .active_review()
                    .map_or("plan-review", |r| r.stage.as_str());
                let source_line = issue
                    .active_review()
                    .and_then(|r| r.source_note.as_deref())
                    .map_or_else(String::new, |n| format!("The plan's result note is {n}.\n"));
                let mut parts = vec![
                    Part::Whole(format!(
                        "The plan review ({stage_name}) of {id} ({title}) is disputed, and your \
                         ruling is final. It is {source}.\n{source_line}The plan's checks:\n",
                        title = issue.title,
                    )),
                    checks(issue, false, &pointer),
                ];
                parts.extend(finding(issue, FINDING_JUDGED));
                parts.extend(open_questions(issue));
                parts.extend(person_checks(issue, "The person's checks:\n", &pointer));
                if let Some(points) = issue
                    .active_review()
                    .map(|r| &r.block_points)
                    .filter(|p| !p.is_empty())
                {
                    parts.push(Part::Whole("The disputed points:\n".into()));
                    parts.push(list(id, points, true, POINTS, &pointer));
                }
                parts.extend(passage_text(
                    passages,
                    &Passage::Review,
                    format!(
                        "{leave}\n{hold}\n",
                        leave = leave_the_folder(reads),
                        hold = hold_to_the_issue(id),
                    ),
                    Some(id),
                ));
                let questions = if issue.open_question().is_some() {
                    format!("\n{}", rule_question_command(id))
                } else {
                    String::new()
                };
                parts.push(Part::Command(format!(
                    "Then run, with one line per disputed point, in its order: temet-work rule \
                     {id} \"1 upheld: <why>\" \"2 rejected: <why>\" ...\n\
                     With no point upheld the plan passes; upheld points return to the revision \
                     target and pass this review once its updated result is recorded, with no \
                     further reviewer round, unless the new plan takes up or drops change: \
                     none.{questions}"
                )));
                return parts;
            }
            let mut parts = if review {
                vec![
                    Part::Whole(format!(
                        "The review of {id} ({title}) is disputed, and your ruling is final. It is \
                         {source}.\n\
                         {to_review}The plan's checks:\n",
                        title = issue.title,
                    )),
                    checks(issue, false, &pointer),
                ]
            } else {
                vec![Part::Whole(format!(
                    "An agent of {id} ({title}) cannot go on without a decision, and your ruling \
                     is final. It is {source}. Read what you need of it with temet-work issue {id} \
                     and temet-work notes {id}.\n",
                    title = issue.title,
                ))]
            };
            parts.extend(open_questions(issue));
            if !review {
                parts.push(Part::Command(rule_question_command(id)));
                return parts;
            }
            parts.extend(person_checks(issue, "The person's checks:\n", &pointer));
            if let Some(rev) = issue.active_review().filter(|r| r.seats.len() > 1) {
                parts.push(Part::Whole(
                    "The disputed points in reviewer order:\n".into(),
                ));
                parts.push(list(id, &rev.block_points, true, POINTS, &pointer));
            } else {
                parts.extend(rounds(issue, &pointer));
            }
            parts.extend(passage_text(
                passages,
                &Passage::Review,
                format!(
                    "{leave}\n\
                     Read the pull request with temet-work change {id} (with --by-commit for each \
                     commit), its files with temet-work show PROJECT PATH --at {id}, and CI's results \
                     with temet-work ci {id}. Read the review rounds listed above, with the author's \
                     replies; temet-work issue {id} lists the rounds again. Decide whether it merges.\n\
                     {hold}\n",
                    leave = leave_the_folder(reads),
                    hold = hold_to_the_issue(id),
                ),
                Some(id),
            ));
            let questions = if issue.open_question().is_some() {
                format!("\n{}", rule_question_command(id))
            } else {
                String::new()
            };
            parts.push(Part::Command(format!(
                "Then run, with one line per disputed point, in its order: temet-work rule {id} \
                 \"1 upheld: <why>\" \"2 rejected: <why>\" ...\n\
                 With no point upheld it merges; the author fixes the upheld points only, and the \
                 change merges once CI passes, with no review after it.{questions}"
            )));
            parts
        }
        Role::Investigator | Role::Analyst => vec![Part::Command(format!(
            "Answer questions about {id}: {title}. It is {source}. Change no file.",
            title = issue.title,
        ))],
    }
}

/// The questions put to the arbiter that no ruling has answered, each with its number, asker and
/// options.
fn open_questions(issue: &Issue) -> Vec<Part> {
    let mut parts = Vec::new();
    for q in issue.questions.iter().filter(|q| q.ruled.is_none()) {
        let how = if q.stall {
            "stopped moving, and temet-work raised its last reply as a question"
        } else {
            "asked"
        };
        let options: String = q
            .options
            .iter()
            .enumerate()
            .map(|(n, o)| format!("\n  option {}: {o}", n + 1))
            .collect();
        parts.push(Part::Whole(format!(
            "Question {n} from the {role} {from}, which {how}:\n{text}{options}\n",
            n = q.n,
            role = q.from_role.name(),
            from = q.from,
            text = q.text,
        )));
    }
    parts
}

/// The command that rules the questions put to the arbiter.
fn rule_question_command(id: &IssueId) -> String {
    format!(
        "Rule each open question with its ruling on standard input: temet-work rule {id} \
         --question N - <<'RULING'\n<the ruling>\nRULING\n\
         The ruling is final: it reaches the agent that asked as a message, and is recorded as a \
         decision a person may overturn."
    )
}

/// The permission an agent starts with when no setting names one.
fn builtin_permission() -> String {
    match crate::settings::builtin("permission") {
        Some(v) => v.to_string(),
        None => String::new(),
    }
}

/// Said after a check, point, fix point or reply of `issue` that a brief or a
/// message cuts short.
fn cut_pointer(issue: &IssueId) -> String {
    format!(" (cut here; temet-work issue {issue} prints it whole)")
}

/// Said after a kept rule that a brief cuts short. `status` lists every kept
/// rule whole, so no command of its own is needed for them.
const RULE_POINTER: &str = " (cut here; temet-work status prints it whole, under Rules)";

/// What a list of points to fix calls one, and several.
const TO_FIX: (&str, &str) = ("point to fix", "points to fix");

/// What a list of a review round's points calls one, and several.
const POINTS: (&str, &str) = ("point", "points");

/// What every brief says, before its kept rules, about a person stopping the agent in its own
/// terminal.
pub const STOP: &str = "If a person types into this terminal and tells you to stop, stop: do no \
more of the task, say where it stands, and wait until they tell you to go on. A message \
temet-work types here, such as a reminder that the issue is still waiting on you, does not lift \
the stop. A person who wants temet-work to start no more work runs temet-work hold in a shell \
outside any agent's terminal.";

/// The text of a brief before its [`STOP`] paragraph, for tests of how the task itself ends.
/// Panics when the brief has no such paragraph.
#[cfg(test)]
pub(crate) fn before_stop(task: &str) -> &str {
    task.split_once(&format!("\n\n{STOP}"))
        .map(|(before, _)| before)
        .unwrap_or_else(|| panic!("no stop paragraph in: {task}"))
}

/// The brief's parts laid out, ending with [`STOP`] and then the kept rules,
/// with where each of its passages lies in the text.
fn with_rules(
    parts: Vec<Part>,
    notes: &[(ProjectId, String)],
    rules: &[String],
    passages: &Passages,
    issue: Option<&IssueId>,
) -> (String, Vec<crate::variants::Span>) {
    laid_out_spans(rule_parts(parts, notes, rules, passages, issue, Vec::new()))
}

fn rule_parts(
    mut parts: Vec<Part>,
    notes: &[(ProjectId, String)],
    rules: &[String],
    passages: &Passages,
    issue: Option<&IssueId>,
    evidence: Vec<Part>,
) -> Vec<Part> {
    let at = match parts.last() {
        Some(Part::Command(_)) => parts.len() - 1,
        _ => parts.len(),
    };
    let mut before = project_notes_under(notes, passages, issue);
    before.extend(evidence);
    before.extend(passage(passages, &Passage::End, Vec::new(), issue));
    parts.splice(at..at, before);
    parts.push(Part::Command(format!("\n\n{STOP}")));
    if !rules.is_empty() {
        let mut kept = vec![Part::Whole("\n\nRules from overturned decisions:\n".into())];
        let entries = rules
            .iter()
            .map(|r| entry("- ".into(), r, RULE_POINTER))
            .collect();
        kept.push(Part::latest(Rank::Rules, entries, |left: Range<usize>| {
            let rules = if left.len() == 1 {
                "rule is"
            } else {
                "rules are"
            };
            format!(
                "{} earlier {rules} left out here; temet-work status lists every kept rule whole, \
                 under Rules.\n",
                left.len()
            )
        }));
        parts.extend(passage(passages, &Passage::Rules, kept, issue));
    }
    parts
}

/// [`project_notes`] as a variant leaves them: each project's text is its own
/// passage, `project:ID`.
fn project_notes_under(
    notes: &[(ProjectId, String)],
    passages: &Passages,
    issue: Option<&IssueId>,
) -> Vec<Part> {
    notes
        .iter()
        .flat_map(|n| {
            let own = project_notes(std::slice::from_ref(n));
            passage(passages, &Passage::Project(n.0.clone()), own, issue)
        })
        .collect()
}

/// Each repository's own text for the role, under the repository's name: what
/// its `.temet-work/config.toml` names in `[briefs]`. It is cut first when the
/// brief would be over [`fit::LIMIT`] bytes.
fn project_notes(notes: &[(ProjectId, String)]) -> Vec<Part> {
    notes
        .iter()
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(project, text)| {
            Part::Cut(
                Rank::Project,
                format!(
                    "\n{project}'s own instructions:\n{}\n\n",
                    text.trim()
                ),
                format!(
                    "[The rest of {project}'s instructions is left out to hold this to 100 KiB; its \
                     .temet/flow.toml and the role files it names have them whole.]\n\n"
                ),
            )
        })
        .collect()
}

/// `text` as an entry of a list: after `mark`, cleaned and cut with `pointer`,
/// each later line indented under the first.
fn entry(mark: String, text: &str, pointer: &str) -> Entry {
    let item = Item::new(text);
    let pointer = pointer.to_string();
    let by = mark.len();
    Box::new(move |cap| format!("{mark}{}\n", item.printed(by, cap, &pointer)))
}

/// `items` of `issue` as a list a reader acts on: numbered from 1, or as
/// bullets. `what` names one item and several, for the line counting those left
/// out.
fn list(
    issue: &IssueId,
    items: &[String],
    numbered: bool,
    what: (&'static str, &'static str),
    pointer: &str,
) -> Part {
    let entries = (1..)
        .zip(items)
        .map(|(n, text)| entry(mark(numbered, n), text, pointer))
        .collect();
    Part::acted_on(entries, left_out(issue, what, numbered))
}

/// What starts entry `n` of a list: its number, or a bullet.
fn mark(numbered: bool, n: usize) -> String {
    if numbered {
        format!("{n}. ")
    } else {
        "- ".into()
    }
}

/// A check as a brief prints it.
fn check_text(c: &Check) -> String {
    format!("{} (shown by: {})", c.done_when, c.proven_by)
}

/// The plan's checks of `issue` as a list a reader acts on, cut with
/// `pointer`: numbered as `--failed` takes them, or as bullets.
fn checks(issue: &Issue, numbered: bool, pointer: &str) -> Part {
    let entries = (1..)
        .zip(issue.plan.iter().flat_map(|p| &p.checks))
        .map(|(n, c)| entry(mark(numbered, n), &check_text(c), pointer))
        .collect();
    Part::acted_on(entries, left_out(&issue.id, ("check", "checks"), numbered))
}

/// The finding of a plan that changes nothing, under `heading`; nothing for any other plan.
fn finding(issue: &Issue, heading: &str) -> Vec<Part> {
    let Some(text) = issue.finding() else {
        return Vec::new();
    };
    vec![
        Part::Whole(heading.to_string()),
        Part::Cut(
            Rank::ActedOn,
            format!("{text}\n"),
            format!(
                "[The rest of the finding is left out here; temet-work issue {} prints it whole.]\n",
                issue.id
            ),
        ),
    ]
}

/// What a reader of a plan review is told before a finding.
const FINDING_JUDGED: &str = "The plan changes nothing (change: none). Judge its finding against \
                              the issue. Once it is approved it is posted on the issue as it \
                              stands, and the issue is closed with no branch or pull request:\n";

/// The checks a person holds `issue` to, under `heading`, as a list a reader
/// acts on, each cut with `pointer` as the plan's checks are; nothing when the
/// person gave none.
fn person_checks(issue: &Issue, heading: &str, pointer: &str) -> Vec<Part> {
    if issue.person_checks.is_empty() {
        return Vec::new();
    }
    let entries = issue
        .person_checks
        .iter()
        .map(|c| {
            let text = if c.proven_by.trim().is_empty() {
                c.done_when.clone()
            } else {
                check_text(c)
            };
            entry(mark(false, 0), &text, pointer)
        })
        .collect();
    vec![
        Part::Whole(heading.to_string()),
        Part::acted_on(
            entries,
            left_out(&issue.id, ("person's check", "person's checks"), false),
        ),
    ]
}

/// The line saying which items of a list of `issue`'s are left out, by their
/// numbers in a numbered list, and that `temet-work issue` lists them. `what`
/// names one and several.
fn left_out(
    issue: &IssueId,
    what: (&'static str, &'static str),
    numbered: bool,
) -> impl Fn(Range<usize>) -> String + 'static {
    let issue = issue.clone();
    move |left: Range<usize>| {
        let (one, several) = what;
        let rest = format!("left out here; temet-work issue {issue} lists every one whole.\n");
        match (numbered, left.len()) {
            (true, 1) => format!("{} {} is {rest}", capital(one), left.end),
            (true, _) => format!(
                "{} {} to {} are {rest}",
                capital(several),
                left.start + 1,
                left.end
            ),
            (false, 1) => format!("1 more {one} is {rest}"),
            (false, n) => format!("{n} more {several} are {rest}"),
        }
    }
}

/// `word` with its first letter a capital.
fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// An arbiter's review rounds of `issue`, each point and reply cut with
/// `pointer`: the latest always, and the latest of the earlier ones that fit.
/// None before the first round ends.
fn rounds(issue: &Issue, pointer: &str) -> Vec<Part> {
    let mut blocks = crate::text::round_blocks(issue, Some(pointer));
    let Some(latest) = blocks.pop() else {
        return Vec::new();
    };
    let id = issue.id.clone();
    let round = issue.reviews.last().map_or(0, |r| r.round);
    let earlier: Vec<Entry> = blocks
        .into_iter()
        .map(|b| -> Entry { Box::new(move |_| b.clone()) })
        .collect();
    vec![
        Part::Whole("Review rounds:\n".into()),
        Part::latest(Rank::EarlierRounds, earlier, move |left: Range<usize>| {
            let rounds = if left.len() == 1 {
                "round is"
            } else {
                "rounds are"
            };
            format!(
                "  {} earlier {rounds} left out here; temet-work issue {id} lists every round \
                 whole.\n",
                left.len()
            )
        }),
        Part::Cut(
            Rank::LatestRound,
            latest,
            format!(
                "  The rest of round {round} is left out here; temet-work issue {} prints it \
                 whole.\n",
                issue.id
            ),
        ),
        Part::Whole(crate::text::after_rounds(issue)),
    ]
}

/// One place an investigator files issues in: a project, or an area whose tracker
/// holds its repositories' issues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Covered {
    /// The project or area, as `temet-work file` takes it.
    pub source: ProjectId,
    /// The tracker's name for it.
    pub tracker: String,
    /// Whether it is an area.
    pub area: bool,
    /// The repositories whose issues it holds, by the id `temet-work show` and
    /// `temet-work search` take.
    pub repos: Vec<ProjectId>,
}

fn filing_rules(formats: &[(ProjectId, crate::flow::Facts)]) -> String {
    let mut text = String::new();
    for (project, facts) in formats {
        if !facts.issue_sections.is_empty() {
            text.push_str(&format!(
                "For {project}, include these headings in the issue body: ## {}.\n",
                facts.issue_sections.join(", ## ")
            ));
        }
        if facts.filed_by {
            text.push_str(&format!("For {project}, the issue needs a Filed by session ID. line. The daemon adds it when it knows your session.\n"));
        }
    }
    text
}

/// What an investigator is told about its group.
#[derive(Debug)]
pub struct Investigating<'a> {
    pub formats: Vec<(ProjectId, crate::flow::Facts)>,
    /// The group.
    pub group: &'a crate::model::Group,
    /// Where it files issues.
    pub covered: Vec<Covered>,
    /// The issues there that a person closed, in the tracker's order.
    pub closed: Vec<&'a Issue>,
    /// Each repository's `investigate` setting, under the repository's name.
    pub notes: Vec<(ProjectId, String)>,
    /// The milestone its issues get when it names none.
    pub milestone: Option<crate::ids::MilestoneId>,
}

/// Writes the brief for a group's investigator, run in `place`. It names no tool
/// or service: the investigator files issues through `temet-work file`.
pub fn investigate(what: &Investigating, place: Workplace, rules: &[String]) -> Brief {
    let g = what.group;
    let (folder_note, docs_and_code) = match &place.reads {
        ReadersFolder::Checkout(here) => ("", investigator_reads_here(here)),
        ReadersFolder::Empty if place.shared => (
            "Another issue's author is changing files in this folder: do not switch its branch or \
             change anything here.\n",
            INVESTIGATOR_READS.to_string(),
        ),
        ReadersFolder::Empty => ("", INVESTIGATOR_READS.to_string()),
    };
    let covered: String = what
        .covered
        .iter()
        .map(|c| {
            if c.area {
                let repos: Vec<String> = c.repos.iter().map(ToString::to_string).collect();
                format!(
                    "- {}: {} in its tracker, for the area's repositories {}\n",
                    c.source,
                    c.tracker,
                    repos.join(", ")
                )
            } else {
                format!("- {}: {} in its tracker\n", c.source, c.tracker)
            }
        })
        .collect();
    let milestone = match (&what.milestone, g.milestones.len()) {
        (Some(m), 1) => {
            format!("Each issue you file goes in milestone {m}, the one the group takes.\n")
        }
        (Some(m), _) => {
            let all: Vec<String> = g.milestones.iter().map(ToString::to_string).collect();
            format!(
                "Each issue you file goes in milestone {m}, the last the group takes; to file one in \
                 another the group takes, add --milestone M. The group takes, first to last: {}.\n",
                all.join(", ")
            )
        }
        (None, _) => "The group takes issues of every milestone; file them with none.\n".into(),
    };
    let notes: String = what
        .notes
        .iter()
        .map(|(p, text)| format!("For {p}:\n{}\n", text.trim_end()))
        .collect();
    let notes = if notes.is_empty() {
        String::new()
    } else {
        format!("What the projects add:\n{notes}")
    };
    let (read_open, never) = if what.closed.is_empty() {
        (
            "The open issues of each project, so you know what is covered already.",
            "Never file an issue an open one already covers.",
        )
    } else {
        (
            "The open issues of each project, and the ones a person closed, listed below, so you \
             know what is covered already and what was turned down.",
            "Never file an issue that an open one, or one a person closed, already covers.",
        )
    };
    let id = &g.id;
    let mut parts = vec![
        Part::Whole(format!(
            "Investigate for group {name} ({id}): its work queue is short. Find the work that should \
             come next and file an issue for each item.\n\
             {folder_note}It takes issues from:\n{covered}{milestone}\
             {docs_and_code}\n\
             Read, in this order:\n\
             1. Each project's docs at that head, for work they plan that is not built yet.\n\
             2. {read_open}\n\
             Then file one issue for each planned item no open issue covers:\n",
            name = g.name,
        )),
        Part::Command(format!(
            "temet-work file PROJECT \"<title>\" - <<'BODY'\n\
             <the issue body for PROJECT>\n\
             BODY\n\
             PROJECT is one of the ids above. The reply names the new issue. File the issue another \
             waits for first, then file the waiting one with --depends-on and the id the reply named, \
             once for each issue it waits for: the tracker links it as blocked by them.\n\
             {never} Change no file.\n{}",
            filing_rules(&what.formats)
        )),
    ];
    if !what.closed.is_empty() {
        parts.extend(closed_list(id, &what.closed));
    }
    parts.extend([
        Part::Whole(notes),
        Part::Command(format!(
            "When you have filed every issue you found, run: temet-work investigated {id}"
        )),
    ]);
    Brief {
        role: Role::Investigator,
        issue: None,
        task: with_rules(parts, &place.notes, rules, &place.passages, None).0,
        runtime: None,
        model: None,
        effort: None,
        permission: builtin_permission(),
        folder: place.folder,
        session_id: None,
        compact_at: None,
        subagent_model: None,
        sandbox: None,
    }
}

/// What an analyst's brief is written from.
pub struct Analysing<'a> {
    pub formats: Vec<(ProjectId, crate::flow::Facts)>,
    /// The group.
    pub group: &'a crate::model::Group,
    /// The analysis.
    pub analysis: &'a crate::offering::Analysis,
    /// Its score group's figures in the latest trend read.
    pub trend: Option<crate::trend::TrendGroup>,
    /// The main score.
    pub measure: String,
    /// The projects the group works.
    pub projects: Vec<ProjectId>,
    /// `analyst_budget`, in cents.
    pub budget: u64,
}

/// Writes the brief for a group's analyst, run in `place`, which is no
/// checkout. It reads through temet-work only, offers one change with
/// `temet-work offer`, and says it is done with `temet-work analysed`.
pub fn analyse(what: &Analysing, place: Workplace, rules: &[String]) -> Brief {
    let g = what.group;
    let id = &g.id;
    let a = what.analysis;
    let why = match &a.trigger {
        crate::offering::Trigger::Weekly => format!(
            "It is the weekly analysis: {} is the score group with the worst {} over the last 30 \
             days.",
            a.score_group, what.measure
        ),
        crate::offering::Trigger::Fell { score_group } => format!(
            "{score_group} fell: its {} over the last 7 days is outside the 95% interval of the \
             30 days before, on the worse side.",
            what.measure
        ),
    };
    let figures = what.trend.as_ref().map_or_else(String::new, |t| {
        let f = |m: i64| format!("{}.{:03}", m / 1000, (m % 1000).abs());
        format!(
            " Its mean over 30 days is {} over {} steps; over the last 7 days {} over {} steps; \
             the interval of the 30 days before is {} to {}.",
            f(t.mean_milli),
            t.count,
            f(t.recent_milli),
            t.recent_count,
            f(t.low_milli),
            f(t.high_milli)
        )
    });
    let stage = crate::trend::stage_of(&a.score_group);
    let projects: Vec<String> = what.projects.iter().map(ToString::to_string).collect();
    let projects = projects.join(", ");
    let parts = vec![
        Part::Whole(format!(
            "Analyse for group {name} ({id}). A score group is one stage run by one brief and one \
             agent, keyed STAGE|BRIEF|AGENT. {why}{figures}\n\
             The main score is {measure}. Find the pattern behind it in {stage} and offer one \
             change that should improve it. The projects are {projects}.\n{formats}\
             Read, through temet-work only, never from a checkout, the database or any other file \
             on this machine:\n\
             1. The scores: temet-work scores --by stage, --by brief and --by agent.\n\
             2. The steps of that stage's issues: temet-work issue N, temet-work notes N, and \
             temet-work steps N, which gives each step's and agent's corpus manifest and the \
             corrections, verdicts and lessons the session store recorded for its session.\n\
             3. The corpus those sessions ran under: temet-work text PROJECT KEY prints a file of \
             a manifest by its key.\n\
             4. The working set: temet-work cases PROJECT, and temet-work cases PROJECT --case KEY \
             for one case.\n\
             5. Code: {code}\n\
             You may not read the holdout, the hidden tests or the scorers, here or anywhere \
             else: temet-work refuses them, and reading them another way defeats the test of \
             your change.\n",
            name = g.name,
            formats=filing_rules(&what.formats),
            measure = what.measure,
            code = INVESTIGATOR_READS,
        )),
        Part::Command(
            "Offer one change, with the working-set cases you expect it to fix and to break, at \
             least one:\n\
             temet-work offer - <<'OFFER'\n\
             {\"project\": \"PROJECT\", \"role\": \"ROLE\", \"pattern\": \"<the pattern you \
             found>\", \"expects_fix\": [\"CASE\"], \"expects_break\": [], \"change\": CHANGE}\n\
             OFFER\n\
             CHANGE is one of:\n\
             - instruction pieces: {\"kind\": \"pieces\", \"pieces\": [{\"in\": \"config|work|brief\", \
             \"path\": \"PATH or PASSAGE\", \"do\": \"add|replace|withhold\", \"text\": \"...\"}]}. A \
             piece is an instruction file the runtime loads (an .md file such as AGENTS.md, a rule, \
             an agent, a skill or a command) or a passage of the stage brief. Removing a piece that \
             does nothing is a withhold; merging two that repeat each other is a replace of one and \
             a withhold of the other. A replace or withhold names a file the stage's steps loaded.\n\
             - the agent, model and effort for the stage: {\"kind\": \"agent\", \"runtime\": \"...\", \
             \"model\": \"...\", \"effort\": \"...\"}\n\
             - a change to code, filed as an ordinary issue: {\"kind\": \"code\", \"title\": \"...\", \
             \"text\": \"<the issue body for PROJECT>\"}\n\
             - a lesson for the session store, whose lesson arms test it: {\"kind\": \"lesson\", \"lesson_kind\": \
             \"correction|convention|warning|preference\", \"text\": \"...\"}\n\
             Do not offer a change to a workflow's stages, to a setting, to a hook or to a settings \
             file: none runs in a replay, and temet-work refuses them. A change of pieces or of an \
             agent runs on the working set, then once on the holdout, then live; it goes on only \
             if it beats the control at no more than its cost.\n"
                .into(),
        ),
        Part::Command(format!(
            "When you have offered your change, or found none worth offering, run: temet-work \
             analysed {id}\nYour run stops at analyst_budget, {} cents.",
            what.budget
        )),
    ];
    Brief {
        role: Role::Analyst,
        issue: None,
        task: with_rules(parts, &place.notes, rules, &place.passages, None).0,
        runtime: None,
        model: None,
        effort: None,
        permission: builtin_permission(),
        folder: place.folder,
        session_id: None,
        compact_at: None,
        subagent_model: None,
        sandbox: None,
    }
}

/// An issue a person closed, in the words an investigator's brief and
/// `temet-work closed` give it.
pub(crate) fn closed_issue(issue: &Issue) -> String {
    format!("{} {}", issue.id, issue.title)
}

/// The issues a person closed as `group`'s investigator's brief lists them,
/// under a line saying what they are: the first that fit, then a line counting
/// the others.
fn closed_list(group: &crate::ids::GroupId, closed: &[&Issue]) -> [Part; 2] {
    let command = format!("temet-work closed {group}");
    let pointer = format!(" (cut here; {command} prints it whole)");
    let entries = closed
        .iter()
        .map(|i| entry("- ".into(), &closed_issue(i), &pointer))
        .collect();
    [
        Part::Whole(
            "A person closed these issues. Never file one of them again, because closing an \
             issue is how a person says no, and a person who wants it built reopens it:\n"
                .into(),
        ),
        Part::first(Rank::Closed, entries, move |left: Range<usize>| {
            let issues = if left.len() == 1 {
                "issue a person closed is"
            } else {
                "issues a person closed are"
            };
            format!(
                "{} more {issues} left out here; {command} prints every one.\n",
                left.len()
            )
        }),
    ]
}

/// What an investigator hears when it has been idle a while.
pub fn investigation_nudge(group: &crate::ids::GroupId) -> String {
    marked(format_args!(
        "The investigation for {group} is still running. If you have filed every issue you found, \
         run: temet-work investigated {group}. If a choice stops you, take the default you would \
         defend, say so, and finish."
    ))
}

/// The settings no agent may set.
fn only_a_persons() -> Vec<&'static str> {
    crate::settings::specs()
        .filter(|s| matches!(s.agents, crate::settings::Agents::MayNot(_)))
        .map(|s| s.key)
        .collect()
}

/// How an author is to reply to each point of a block.
const SAYING: &str = "saying what you did about it or why you did not";

/// `items` as a list numbered from 1, one to a line, each later line of an item
/// indented under it.
pub(crate) fn numbered(items: &[String]) -> String {
    (1..)
        .zip(items)
        .map(|(n, p)| {
            let mark = format!("{n}. ");
            format!("{mark}{}\n", indented(p, mark.len()))
        })
        .collect()
}

/// The most points a review block takes, new and kept open together.
pub(crate) const MOST_POINTS: usize = 300;

/// One `--reply` for each of `count` points, as `temet-work ready` takes them.
/// Past [`MOST_POINTS`], which only a block from an older log can be, the first
/// and the last stand for the rest.
pub(crate) fn reply_flags(count: usize) -> String {
    let flag = |n: usize| format!("--reply \"<reply to point {n}>\"");
    if count > MOST_POINTS {
        return format!(
            "{} ... {} (one --reply for each of the {count} points, in their order)",
            flag(1),
            flag(count)
        );
    }
    (1..=count).map(flag).collect::<Vec<_>>().join(" ")
}

/// What an author is told when the review or the checks found things to fix
/// (`points`) on `issue`, which changes `repos`, held to `fit::LIMIT` bytes
/// as a brief is.
pub fn fixes(issue: &Issue, repos: &[ProjectId], points: &[String]) -> String {
    fixes_hearing(issue, repos, points, &[])
}

/// [`fixes`], telling the author too the notes `heard` that others wrote on
/// the issue since its last message, before the command it ends with.
pub fn fixes_hearing(
    issue: &Issue,
    repos: &[ProjectId],
    points: &[String],
    heard: &[Note],
) -> String {
    laid_out(fix_parts(issue, repos, points, heard))
}

fn fix_parts(issue: &Issue, repos: &[ProjectId], points: &[String], heard: &[Note]) -> Vec<Part> {
    let id = &issue.id;
    let laid_out = |mut parts: Vec<Part>| {
        let at = parts.len() - 1;
        parts.splice(at..at, since_last(id, heard));
        parts
    };
    let pointer = cut_pointer(id);
    let lacking = repos.iter().filter(|r| !issue.pulls.contains_key(*r));
    let numbers: String = if repos.len() > 1 {
        lacking
            .map(|r| format!(" {r}=<pull request number>"))
            .collect()
    } else if lacking.count() > 0 {
        " <pull request number>".into()
    } else {
        String::new()
    };
    let fix_these = || Part::Whole("Fix these, from the review or the checks:\n".into());
    if issue.to_tell() == Some(Role::Refiner) {
        return laid_out(vec![
            Part::Whole(format!("Revise the plan for {id}. Address these points:\n")),
            list(id, points, false, TO_FIX, &pointer),
            Part::Command(format!(
                "Then record the updated plan with temet-work note {id} --kind result - and run \
                 temet-work plan {id} -"
            )),
        ]);
    }
    if issue.fixing_in_review() {
        return laid_out(vec![
            Part::Whole(format!(
                "CI failed on the commit pushed to {id} during its review. Fix these now, in this \
                 review:\n"
            )),
            list(id, points, false, TO_FIX, &pointer),
            Part::Command(push_in_review(id)),
        ]);
    }
    let Some(block) = issue.block_to_answer() else {
        return laid_out(vec![
            fix_these(),
            list(id, points, false, TO_FIX, &pointer),
            Part::Command(format!("Then push and run: temet-work ready {id}{numbers}")),
        ]);
    };
    let run = format!(
        "temet-work ready {id}{numbers} {}\nA ready without one reply for each point is refused.",
        reply_flags(block.points.len())
    );
    let round = block.round;
    if points == block.points.as_slice() {
        laid_out(vec![
            Part::Whole(format!(
                "Review round {round} blocked {id}. Fix each of its points:\n"
            )),
            list(id, points, true, POINTS, &pointer),
            Part::Command(format!(
                "Then push and run this, with one reply for each point, in this order, {SAYING}:\n{run}"
            )),
        ])
    } else {
        laid_out(vec![
            fix_these(),
            list(id, points, false, TO_FIX, &pointer),
            Part::Whole(format!(
                "Then push and run this, with one reply for each point of review round {round}, in \
                 this order, {SAYING}:\n"
            )),
            list(id, &block.points, true, POINTS, &pointer),
            Part::Command(run),
        ])
    }
}

/// How an author whose issue fixes in review what CI found on a commit pushed
/// during the review ([`Issue::fixing_in_review`]) finishes: it pushes, tells
/// the reviewer, and runs no `ready`.
fn push_in_review(issue: &IssueId) -> String {
    format!(
        "Then commit and push to the pull request, and tell the reviewer what changed: \
         temet-work tell {issue} reviewer -\n\
         Do not run temet-work ready: {issue} is already in review, and its reviewer judges the \
         commit once you push it."
    )
}

/// What a code reviewer of `issue` hears about checks that may still run.
fn checks_may_run(issue: &IssueId) -> String {
    format!(
        "The checks may still be running: read the change against the plan and its done-when \
         lines now and do not wait for them. The merge waits for them, and temet-work ci {issue} \
         shows their state.\n"
    )
}

/// The review round `issue` is in, or its latest.
fn under_review(issue: &Issue) -> u8 {
    match issue.stage {
        crate::model::Stage::InReview { round } => round,
        _ => issue.round,
    }
}

/// What a reviewer of round `round` of `issue` judges besides the change: the
/// plan's checks, numbered as `--failed` takes them, and the points of the round
/// before with the author's reply to each, numbered as `--open` takes them.
fn to_judge(issue: &Issue, round: u8, pointer: &str) -> Vec<Part> {
    let mut parts = vec![
        Part::Whole("The plan's checks, numbered as --failed takes them:\n".into()),
        checks(issue, true, pointer),
    ];
    if issue.round == round && !issue.in_pre_worktree_review() {
        for (repo, update) in &issue.preparation.updates {
            if !update.merged.is_empty() {
                parts.push(Part::Whole(format!(
                    "Commits merged into {} in {repo} through {} since the branch diverged\n",
                    update.default_branch, update.base
                )));
                let entries = update
                    .merged
                    .iter()
                    .map(|line| -> Entry {
                        let item = Item::new(line);
                        let pointer = pointer.to_string();
                        Box::new(move |cap| format!("- {}\n", item.printed(2, cap, &pointer)))
                    })
                    .collect();
                parts.push(Part::acted_on(entries, |left: Range<usize>| {
                    format!("{} more commits omitted\n", left.len())
                }));
                if update.omitted > 0 {
                    parts.push(Part::Whole(format!("{} more commits\n", update.omitted)));
                }
            }
        }
    }
    if issue.active_review().is_some() && !issue.fix.is_empty() {
        parts.push(Part::Whole(
            "Points sent back to this review stage:\n".into(),
        ));
        parts.push(list(&issue.id, &issue.fix, false, TO_FIX, pointer));
    }
    let Some(before) = issue.round_before(round).filter(|r| r.blocks()) else {
        parts.extend(tests_changed(issue, round));
        return parts;
    };
    let entries = (1..)
        .zip(&before.points)
        .map(|(n, p)| -> Entry {
            let point = Item::new(p);
            let reply = before.replies.get(n - 1).map(|r| Item::new(r));
            let pointer = pointer.to_string();
            Box::new(move |cap| {
                let reply = reply.as_ref().map_or_else(
                    || "none on record".to_string(),
                    |r| r.printed(5, cap, &pointer),
                );
                format!(
                    "{n}. {}\n   The author's reply: {reply}\n",
                    point.printed(5, cap, &pointer)
                )
            })
        })
        .collect();
    parts.push(Part::Whole(format!(
        "Review round {} blocked on these points, numbered as --open takes them:\n",
        before.round
    )));
    parts.push(Part::acted_on(entries, left_out(&issue.id, POINTS, true)));
    parts.extend(tests_changed(issue, round));
    parts
}

/// What the change of round `round` of `issue` does to its tests, as its
/// reviewer is told: the tests and assertions it removes or skips, and the
/// plan's bug test run at the merge base and at the head.
fn tests_changed(issue: &Issue, round: u8) -> Vec<Part> {
    use crate::tests_changed::{RunOutcome, TestChangeKind};
    let report = issue.tests.as_ref().filter(|t| t.round == round);
    let mut parts = Vec::new();
    match report.and_then(|t| t.size.as_ref()) {
        None => parts.push(Part::Whole(
            "The change's size was not read for this round.\n".into(),
        )),
        Some(sizes) => {
            let several = issue.plan.as_ref().is_some_and(|p| p.repos.len() > 1);
            for s in sizes {
                let repo = if several {
                    format!("{}: ", s.repo)
                } else {
                    String::new()
                };
                parts.push(Part::Whole(format!(
                    "The change: {repo}+{} -{} lines in {} files.\n",
                    s.added, s.removed, s.files
                )));
            }
        }
    }
    match report.and_then(|t| t.changes.as_ref()) {
        None => parts.push(Part::Whole(
            "The change's removed and skipped tests were not read for this round.\n".into(),
        )),
        Some(changes) if changes.is_empty() => parts.push(Part::Whole(
            "The change removes no test or assertion and skips no test.\n".into(),
        )),
        Some(changes) => {
            let several = issue.plan.as_ref().is_some_and(|p| p.repos.len() > 1);
            parts.push(Part::Whole(
                "The change removes or skips these tests; judge each:\n".into(),
            ));
            let entries = changes
                .iter()
                .map(|c| -> Entry {
                    let at = if several {
                        format!("{} {}", c.repo, c.path)
                    } else {
                        c.path.clone()
                    };
                    let line = match c.kind {
                        TestChangeKind::TestRemoved => {
                            format!("- removes the test {} in {at}\n", c.text)
                        }
                        TestChangeKind::AssertionRemoved => {
                            format!("- removes the assertion `{}` in {at}\n", c.text)
                        }
                        TestChangeKind::TestSkipped => {
                            format!("- skips a test in {at}: `{}`\n", c.text)
                        }
                        TestChangeKind::Unknown => format!("- changes a test in {at}\n"),
                    };
                    Box::new(move |_| line.clone())
                })
                .collect();
            parts.push(Part::acted_on(entries, |left: Range<usize>| {
                format!(
                    "{} more removed or skipped tests are left out here.\n",
                    left.len()
                )
            }));
        }
    }
    let planned = issue.plan.as_ref().and_then(|p| p.bug_test.as_ref());
    match report.and_then(|t| t.bug.as_ref()) {
        Some(run) => {
            let word = |o: RunOutcome| match o {
                RunOutcome::Passed => "PASSED",
                RunOutcome::Failed => "FAILED",
                RunOutcome::NotRun => "was not run",
                RunOutcome::Unknown => "ended in a way this build does not know",
            };
            let commit = |c: &str| {
                if c.is_empty() {
                    "(not known)".to_string()
                } else {
                    c.to_string()
                }
            };
            let verdict = if run.shows_bug() {
                "It shows the bug."
            } else if run.at_base.outcome == RunOutcome::Passed {
                "It does not show the bug: it passes at the merge base."
            } else {
                "It does not show the bug."
            };
            let output = |at: &str, r: &crate::tests_changed::TestRun| {
                let what = match r.outcome {
                    RunOutcome::NotRun => format!("Why it was not run at {at}:"),
                    _ => format!("The last lines it printed at {at}:"),
                };
                if r.tail.trim().is_empty() {
                    format!("{what} none.\n")
                } else {
                    format!("{what}\n    {}\n", indented(r.tail.trim_end(), 4))
                }
            };
            parts.push(Part::Whole(format!(
                "The bug test `{}` {} at the merge base {} and {} at the head {}. {verdict}\n{}{}",
                run.command,
                word(run.at_base.outcome),
                commit(&run.base),
                word(run.at_head.outcome),
                commit(&run.head),
                output("the merge base", &run.at_base),
                output("the head", &run.at_head),
            )));
        }
        None if planned.is_some() => parts.push(Part::Whole(
            "The plan's bug test was not run for this round.\n".into(),
        )),
        None => {}
    }
    parts
}

/// How a reviewer of round `round` of `issue` gives its verdict, with
/// `what` as the placeholder for a block's first point.
fn how_to_judge(issue: &Issue, round: u8, what: &str, several: bool) -> String {
    let id = &issue.id;
    let before = issue
        .round_before(round)
        .filter(|r| r.blocks())
        .map(|r| r.round);
    let (open_flag, open, neither) = match before {
        Some(before) => (
            " [--open N ...]",
            format!(
                " Give --open N for each point of review round {before} that is still not dealt \
                 with: it stays open and joins your block's points, so the author fixes it again \
                 and the next round judges it again. Every point you leave unnamed counts as \
                 resolved, and a block may consist of kept points alone."
            ),
            " and resolves every point, and takes neither --failed nor --open",
        ),
        None => ("", String::new(), " and takes no --failed"),
    };
    let repo = if several {
        format!(
            " A point about one repository's pull request starts with that repository's id and a \
             colon, as in \"REPO: {what}\" with REPO one of the ids listed, and the author hears \
             it with that repository."
        )
    } else {
        String::new()
    };
    format!(
        "Then run: temet-work review {id} approve\n\
         or: temet-work review {id} block \"{what}\" [\"<what else>\" ...] [--failed N ...]{open_flag}\n\
         On a block, give --failed N for each check that does not hold; a check you leave unnamed \
         counts as passed.{open} An approve passes every check{neither}.{repo}"
    )
}

/// What a running reviewer is told when the author is ready again for round
/// `round` of `issue`, with `pulls` as they are now, held to `fit::LIMIT`
/// bytes as a brief is.
pub fn next_round(
    issue: &Issue,
    round: u8,
    pulls: &[Pulled],
    notes: &[(ProjectId, String)],
) -> String {
    next_round_hearing(issue, round, pulls, notes, &[], &ReadersFolder::Empty)
}

/// [`next_round`], telling the reviewer too the notes `heard` that others
/// wrote on the issue since its last message, before the command it ends with.
/// `reads` is what the reviewer's folder is; its stage's text is in its brief.
pub fn next_round_hearing(
    issue: &Issue,
    round: u8,
    pulls: &[Pulled],
    _notes: &[(ProjectId, String)],
    heard: &[Note],
    reads: &ReadersFolder,
) -> String {
    laid_out(round_parts(
        issue,
        round,
        pulls,
        &Default::default(),
        heard,
        reads,
    ))
}

/// A new review round in parts. `approved` holds the commits this reviewer's
/// session approved; it is told to read only what came after them.
fn round_parts(
    issue: &Issue,
    round: u8,
    pulls: &[Pulled],
    approved: &crate::prompt::Heads,
    heard: &[Note],
    reads: &ReadersFolder,
) -> Vec<Part> {
    let id = &issue.id;
    if issue.active_review().is_some_and(|rev| rev.pre_worktree) {
        let stage_name = issue
            .active_review()
            .map_or("plan-review", |r| r.stage.as_str());
        let source_line = issue
            .active_review()
            .and_then(|r| r.source_note.as_deref())
            .map_or_else(String::new, |n| format!("The plan's result note is {n}.\n"));
        let mut parts = vec![Part::Whole(format!(
            "Updated plan for {id} ({stage_name}, round {round}).\n{source_line}"
        ))];
        parts.extend(finding(issue, FINDING_JUDGED));
        parts.push(Part::Whole("The plan's checks:\n".into()));
        parts.push(checks(issue, false, &cut_pointer(id)));
        parts.push(Part::Whole(format!(
            "{leave}\n{hold}\n",
            leave = leave_the_folder(reads),
            hold = hold_to_the_issue(id),
        )));
        parts.extend(since_last(id, heard));
        parts.push(Part::Command(format!(
            "When the plan holds, run: temet-work review {id} approve\n\
             When it needs revision, run: temet-work review {id} block \"<point>\" ..."
        )));
        return parts;
    }
    let mut parts = vec![Part::Whole(format!(
        "The author pushed fixes for {id}; this is review round {round}.\n\
         {to_review}{since}",
        to_review = to_review(id, pulls),
        since = since_approval(issue, pulls, approved),
    ))];
    parts.extend(to_judge(issue, round, &cut_pointer(id)));
    parts.push(Part::Whole(format!(
        "{leave}\n\
         temet-work change {id} prints the change as it is now, and temet-work ci {id} CI's results \
         for it.\n\
         {running}{hold}\n",
        leave = leave_the_folder(reads),
        running = checks_may_run(id),
        hold = hold_to_the_issue(id),
    )));
    parts.extend(since_last(id, heard));
    parts.push(Part::Command(how_to_judge(
        issue,
        round,
        "<what is still wrong>",
        several(pulls),
    )));
    parts
}

/// What a reviewer reads of a change it approved at `approved`: the commits since,
/// in each repository whose head has moved on. Empty when none has.
fn since_approval(issue: &Issue, pulls: &[Pulled], approved: &crate::prompt::Heads) -> String {
    let id = &issue.id;
    let short = |c: &str| c.get(..12).unwrap_or(c).to_string();
    let open = || pulls.iter().filter(|p| !p.closed && !p.merged);
    let place = |p: &Pulled| {
        if several(pulls) {
            format!(" of {}", p.project)
        } else {
            String::new()
        }
    };
    let mut said = String::new();
    for p in open() {
        let (Some(old), Some(now)) = (approved.get(&p.project), issue.heads.get(&p.project)) else {
            continue;
        };
        if old.head != *now {
            said += &format!(
                "You approved commit {from}{place}, and the commit there now is {to}. Your \
                 approve does not count for {to}: read only the commits since {from}, then give \
                 your verdict.\n",
                from = short(&old.head),
                to = short(now),
                place = place(p),
            );
        }
    }
    if said.is_empty() {
        return said;
    }
    for p in open().filter(|p| !approved.contains_key(&p.project)) {
        said += &format!(
            "You approved no commit of pull request {}{}: read its change whole.\n",
            p.number,
            place(p)
        );
    }
    said + &format!(
        "temet-work change {id} --by-commit prints each commit of the change with its id: the \
         commits after the one you approved are what changed. When that one is not listed, the \
         branch was rebased: the author's new commits are the last ones, and the patch since the \
         approved commit also holds what the default branch gained.\n"
    )
}

impl crate::World {
    /// The stage message for a running or resumed agent.
    pub fn continuation(
        &self,
        agent: &crate::model::Agent,
        issue: &Issue,
        round: Option<u8>,
        points: &[String],
    ) -> crate::prompt::Prompt {
        let heard: Vec<_> = self.notes_since(&agent.id).into_iter().cloned().collect();
        let stage = agent.stage.as_deref();
        let mut parts = if let Some(n) = round {
            let pulls = self.pulled(issue);
            let review = issue.for_review(stage);
            revision_parts(&review, n, &pulls, &heard).unwrap_or_else(|| {
                let approved = if self.session_judged(agent, &issue.id) {
                    issue.approved_at(stage)
                } else {
                    Default::default()
                };
                round_parts(&review, n, &pulls, &approved, &heard, &self.reads_of(agent))
            })
        } else {
            fix_parts(issue, &self.repos_of(issue), points, &heard)
        };
        let at = parts.len().saturating_sub(1);
        let mut evidence = self.evidence(issue, agent.role, stage, &heard);
        if agent.role == Role::Author && issue.plan.is_some() {
            evidence.push(Part::Whole("The plan's checks:\n".into()));
            evidence.push(checks(issue, false, &cut_pointer(&issue.id)));
        }
        parts.splice(at..at, evidence);
        parts.insert(0, Part::Whole(format!("{MARKER} ")));
        self.with_heads(fit::layout(parts, self.prompt_limit(&issue.id)), issue)
    }
}

/// What a running reviewer of round `round` of `issue`, in a folder `reads`
/// describes, hears when its review is offered: the round
/// ([`next_round_hearing`]), or what changed since the head it last heard of.
pub fn review_hearing(
    issue: &Issue,
    round: u8,
    pulls: &[Pulled],
    notes: &[(ProjectId, String)],
    heard: &[Note],
    reads: &ReadersFolder,
) -> String {
    revision_hearing(issue, round, pulls, heard)
        .unwrap_or_else(|| next_round_hearing(issue, round, pulls, notes, heard, reads))
}

/// What a running reviewer hears of a commit pushed to the
/// pull request during round `round` of `issue`, with the notes `heard` since
/// its last message. None when no head moved on since it heard of the round.
pub fn revision_hearing(
    issue: &Issue,
    round: u8,
    pulls: &[Pulled],
    heard: &[Note],
) -> Option<String> {
    revision_parts(issue, round, pulls, heard).map(laid_out)
}

fn revision_parts(issue: &Issue, round: u8, pulls: &[Pulled], heard: &[Note]) -> Option<Vec<Part>> {
    let id = &issue.id;
    let short = |c: &str| c.get(..12).unwrap_or(c).to_string();
    let moved: Vec<(String, String, &ProjectId)> = issue
        .revised_from
        .iter()
        .filter_map(|(repo, from)| Some((short(issue.heads.get(repo)?), short(from), repo)))
        .collect();
    let said = match moved.as_slice() {
        [] => return None,
        [(to, from, _)] if !several(pulls) => format!(
            "The author pushed {to} during this review: judge what changed since {from}, then \
             give your verdict."
        ),
        [(to, from, repo)] => format!(
            "The author pushed {to} to {repo} during this review: judge what changed since \
             {from}, then give your verdict."
        ),
        _ => {
            let pushed: Vec<String> = moved
                .iter()
                .map(|(to, _, repo)| format!("{to} to {repo}"))
                .collect();
            let since: Vec<String> = moved
                .iter()
                .map(|(_, from, repo)| format!("{from} in {repo}"))
                .collect();
            format!(
                "The author pushed {} during this review: judge what changed since {}, then give \
                 your verdict.",
                pushed.join(" and "),
                since.join(" and ")
            )
        }
    };
    let mut parts = vec![Part::Whole(format!(
        "{said} {id} is still in review round {round}.\n\
         temet-work change {id} --by-commit prints each commit of the change with its id: the \
         commits after the one named are what changed. temet-work change {id} prints the change \
         whole, and temet-work ci {id} CI's results for it.\n{running}",
        running = checks_may_run(id),
    ))];
    parts.extend(since_last(id, heard));
    parts.push(Part::Command(how_to_judge(
        issue,
        round,
        "<what is still wrong>",
        several(pulls),
    )));
    Some(parts)
}

/// The notes `heard` on `issue` that others wrote since an agent's last
/// message, as part of its next message; nothing when there are none.
fn since_last(issue: &IssueId, heard: &[Note]) -> Vec<Part> {
    issue_notes_part(
        issue,
        heard,
        "Notes written on it since your last message, oldest first",
    )
}

/// The prompt when the reviewer has used its round's request budget.
pub fn request_verdict(issue: &IssueId, round: u8) -> String {
    marked(format!(
        "Your review of {issue} in round {round} has passed its request budget. Give your verdict now with temet-work review {issue}. Use the instructions in your review brief."
    ))
}

/// What an agent its issue is waiting on hears when it has been idle a while.
/// The last reminder before its session is stopped (`last`) also asks it for a
/// handoff note.
pub fn nudge_before_stop(role: Role, issue: &IssueId, last: bool) -> String {
    let said = nudge(role, issue);
    if !last || role == Role::Investigator {
        return said;
    }
    format!(
        "{said} If you cannot finish, your session will be stopped soon and a fresh agent will \
         take your place: first record where the work stands, what is done and what is left, \
         with temet-work note {issue} --kind handoff - and the text on standard input."
    )
}

/// What an agent its issue is waiting on hears when it has been idle a while.
pub fn nudge(role: Role, issue: &IssueId) -> String {
    let command = match role {
        Role::Refiner => format!("temet-work plan {issue} - with the plan as YAML"),
        Role::Author => format!(
            "temet-work ready {issue} <pull request number>, or repo=number for each repository it changes"
        ),
        Role::Reviewer => format!("temet-work review {issue} approve, or block with what to fix"),
        Role::Arbiter => format!(
            "temet-work rule {issue} with one line per disputed point, \"N upheld: why\" or \"N rejected: why\", \
             or temet-work rule {issue} --question N - with the ruling on standard input for each open question"
        ),
        Role::Investigator | Role::Analyst => {
            return marked(format_args!("{issue} is still waiting on your answer."));
        }
    };
    let arbitrate = if role == Role::Arbiter {
        String::new()
    } else {
        format!(
            "If you cannot go on without a decision you may not make, put the question and its \
             options to the arbiter with temet-work arbitrate {issue} - and the question on \
             standard input; its ruling comes back as a message. "
        )
    };
    marked(format_args!(
        "{issue} is still waiting on you. First answer any message another agent of this issue \
         sent you. If your step is done, run: {command}. {arbitrate}\
         For a numbered reply from a refiner, author or reviewer, use temet-work ask {issue} ROLE -. \
         For a message, use temet-work tell {issue} ROLE -."
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::event::Event;
    use crate::ids::{AgentId, FolderId, GroupId, MachineId, MilestoneId, ProjectId};
    use crate::model::{Check, Plan, Stage};
    use crate::world::World;

    #[test]
    fn a_refiner_is_told_the_effort_rule_the_persons_settings_the_plan_stage_text_and_to_read_the_default_branch()
     {
        the_refiners_brief_says_how_a_plan_sets_the_authors_effort();
        the_refiners_brief_names_the_settings_only_a_person_sets();
        a_refiner_is_told_the_projects_plan_stage_text();
        a_refiner_reads_the_default_branch_not_the_files_in_its_folder();
    }

    fn the_refiners_brief_says_how_a_plan_sets_the_authors_effort() {
        let id = IssueId::new("ankh", "1");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let brief = write(
            Role::Refiner,
            &world.issues[&id],
            None,
            &[],
            Workplace::default(),
            &[],
            &[],
        );
        let example = include_str!("../../../docs/commands.md")
            .split_once("## An issue's workflow")
            .unwrap()
            .1
            .split_once("```sh\n")
            .unwrap()
            .1
            .split_once("\n```")
            .unwrap()
            .0;
        assert!(brief.task.contains(example), "{}", brief.task);
        for line in [
            "A settings: map beside checks: sets the author's effort",
            "effort: low",
            "Each plan replaces all three lists.",
        ] {
            assert!(brief.task.contains(line), "{line} is not in {}", brief.task);
        }
        assert!(!brief.task.contains("model: opus"), "{}", brief.task);
    }

    fn the_refiners_brief_names_the_settings_only_a_person_sets() {
        let id = IssueId::new("ankh", "1");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let brief = write(
            Role::Refiner,
            &world.issues[&id],
            None,
            &[],
            Workplace::default(),
            &[],
            &[],
        );
        let (_, named) = brief
            .task
            .split_once("Only a person sets ")
            .expect("the sentence");
        let (named, _) = named.split_once(':').expect("its end");
        let named: Vec<&str> = named.split(", ").collect();
        for key in ["runtime", "runner", "ci"] {
            assert!(named.contains(&key), "{key} is not in {named:?}");
        }
        assert!(
            brief.task.contains(
                "A plain model is recorded for the runtime the issue's author runs, its group's \
                 agent's, as model.<that runtime>, when you write it, and is refused when that \
                 runtime does not take it; model.<runtime> names the runtime a model is for. An \
                 effort, such as effort: high, is the author's too, and is refused when its \
                 runtime takes no such effort."
            ),
            "{}",
            brief.task
        );
    }

    /// temet-work's own stage file, by path.
    fn own_stage_files() -> [(&'static str, &'static str); 1] {
        [(crate::flow::FILE, include_str!("../../../.temet/flow.toml"))]
    }

    /// A read of `project`'s own files that finds temet-work's own stage file.
    pub(crate) fn own_stages_read(project: &str) -> Event {
        Event::ProjectFileRead {
            project: ProjectId::new(project),
            commit: "5eed1e55b0a710".into(),
            text: None,
            briefs: own_stage_files()
                .iter()
                .map(|(p, t)| ((*p).to_string(), (*t).to_string()))
                .collect(),
        }
    }

    /// A world where project watch's own files are temet-work's stage files.
    fn watch_world() -> World {
        let mut world = World::default();
        world.apply(&Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        world.apply(&own_stages_read("watch"));
        world
    }

    /// What project watch tells an agent of `role` on `issue`.
    fn watch_notes(role: Role, issue: &IssueId) -> Vec<(ProjectId, String)> {
        watch_world().brief_notes_on(issue, &[ProjectId::new("watch")], role)
    }

    /// The task of an agent of `role` on `issue` in project watch, whose own
    /// files are temet-work's stage files.
    fn ruled_task(role: Role, issue: &Issue) -> String {
        let place = Workplace {
            notes: watch_notes(role, &issue.id),
            ..Workplace::default()
        };
        write(
            role,
            issue,
            Some("ankh-morpork/watch"),
            &[],
            place,
            &[],
            &[],
        )
        .task
    }

    /// The heading a project's instructions for a stage come under in a brief.
    const WATCH_RULES: &str = "watch's own instructions:\n";

    #[test]
    fn each_role_hears_its_own_stage_text_and_a_reader_leaves_its_folder_or_shared_checkout_alone()
    {
        each_role_is_told_its_own_stages_text_from_the_projects_stage_file_and_no_other();
        a_reader_is_told_to_leave_its_folder_alone_held_or_not();
        a_reader_in_a_checkout_its_projects_readers_share_reads_the_files_there();
    }

    fn each_role_is_told_its_own_stages_text_from_the_projects_stage_file_and_no_other() {
        let mut issue = lamp_issue();
        issue.plan = Some(plan_of(vec!["the lamp is lit".into()]));
        let world = watch_world();
        let roles = [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter];
        let text = |role| world.stage_text(&issue.id, &ProjectId::new("watch"), role);
        for role in roles {
            let own = text(role);
            let bare = lamp_task(role, &issue);
            let ruled = ruled_task(role, &issue);
            assert!(!bare.contains(WATCH_RULES), "{role:?}:\n{bare}");
            assert!(
                ruled.contains(&format!("{WATCH_RULES}{}\n\n", own.trim())),
                "{role:?}:\n{ruled}"
            );
            for other in roles.into_iter().filter(|r| *r != role) {
                let said = crate::flow::parse(own_stage_files()[0].1)
                    .unwrap()
                    .stage_of(match other {
                        Role::Refiner => crate::model::Step::Refine,
                        Role::Author => crate::model::Step::Author,
                        _ => crate::model::Step::Review,
                    })
                    .and_then(|s| s.brief.clone())
                    .unwrap_or_default();
                let step_of = |r| matches!(r, Role::Reviewer | Role::Arbiter);
                if !said.is_empty() && !(step_of(role) && step_of(other)) {
                    assert!(
                        !ruled.contains(said.trim()),
                        "{role:?} holds {other:?}'s text"
                    );
                }
            }
        }
    }

    fn a_reader_is_told_to_leave_its_folder_alone_held_or_not() {
        let issue = lamp_issue();
        let told = [
            "an author may be changing files in it or be given it while you work",
            "Do not switch its branch or change any file in it.",
            "Make no checkout or clone of any repository, build nothing and run no tests: CI runs \
             the checks on every pull request.",
            "temet-work show PROJECT PATH prints a file",
            "temet-work search PROJECT PATTERN prints each line that matches PATTERN",
            "Add --at ISSUE to read at the head of that issue's pull request",
        ];
        for role in [Role::Refiner, Role::Reviewer, Role::Arbiter] {
            for shared in [false, true] {
                let place = Workplace {
                    shared,
                    ..Workplace::default()
                };
                let task = write(role, &issue, None, &[], place, &[], &[]).task;
                for line in told {
                    assert!(
                        task.contains(line),
                        "{role:?}, shared {shared}: missing {line:?} in:\n{task}"
                    );
                }
            }
        }
        let id = &issue.id;
        let reviewer = lamp_task(Role::Reviewer, &issue);
        for line in [
            format!("temet-work change {id} prints each open pull request whole"),
            format!("temet-work show PROJECT PATH --at {id}"),
            format!("temet-work ci {id} prints each check's state"),
            "judge the code and its tests by reading them, and do not run them again.".to_string(),
        ] {
            assert!(reviewer.contains(&line), "missing {line:?} in:\n{reviewer}");
        }
        let arbiter = lamp_task(Role::Arbiter, &issue);
        assert!(
            arbiter.contains(&format!("CI's results with temet-work ci {id}")),
            "{arbiter}"
        );
        let again = next_round(&issue, 2, &[], &[]);
        for line in told {
            assert!(again.contains(line), "missing {line:?} in:\n{again}");
        }
        assert!(
            again.contains(&format!(
                "temet-work change {id} prints the change as it is now"
            )),
            "{again}"
        );
        for text in [&reviewer, &arbiter, &again] {
            for gone in ["separate checkout", "Run the checks yourself", "git show"] {
                assert!(!text.contains(gone), "{gone:?} in:\n{text}");
            }
        }
    }

    #[test]
    fn a_reviewer_hears_the_checks_its_stage_text_the_last_rounds_points_and_what_changed_since_its_head()
     {
        gathered_round();
        a_reviewer_hears_the_plans_checks_and_its_projects_stage_text_on_every_round();
        a_reviewer_is_told_the_checks_and_the_points_of_the_round_before_by_number();
        a_reviewer_told_of_a_commit_pushed_in_review_judges_what_changed_since_its_head();
    }

    fn gathered_round() {
        use crate::prompt::{Change, Gather, Prompt};
        use crate::runs::tests::{rows, watch_12, world};
        use crate::settings::{Scope, Value};
        let mut w = world();
        let id = watch_12();
        let project = id.project.clone();
        for (at, mut e) in rows().into_iter().take_while(|(at, _)| *at < 6200) {
            if let Event::ReviewFinished { failed, .. } = &mut e {
                *failed = Some(vec![1])
            }
            if let Event::PlanWritten { plan, .. } = &mut e {
                plan.checks
                    .push(Check::new("The rota covers Sam", "Read the rota"));
            }
            w.apply_at(at, &e);
            if at == 4200 {
                w.issues
                    .get_mut(&id)
                    .unwrap()
                    .heads
                    .insert(project.clone(), "f00d".into());
                let receipt = w.receipt(
                    &id,
                    Some("review"),
                    &Prompt::default(),
                    None,
                    true,
                    &mut vec![],
                );
                w.apply(&Event::PromptRecorded {
                    issue: id.clone(),
                    agent: AgentId::new("angua"),
                    receipt: Box::new(receipt),
                });
            }
        }
        let i = w.issues.get_mut(&id).unwrap();
        i.heads.insert(project.clone(), "beef".into());
        let request = w.change_request(&w.issues[&id], "review", 2).unwrap();
        assert_eq!(request.previous_head(&project), Some("f00d"));
        let change = Change {
            files: Some(vec!["watch.rs".into()]),
            project: project.clone(),
            base: "cafe".into(),
            head: "beef".into(),
            commits: Ok(format!("{}beef Fix the rota", "old commit\n".repeat(3000))),
            patch: Ok("+Sam Vimes".into()),
            delta: Some(Ok("+Carrot".into())),
            functions: Ok("added watch.rs:1 fn rota() {}".into()),
        };
        w.gathered.insert(
            request.key(),
            Gather {
                request: request.clone(),
                changes: Some(std::sync::Arc::new(vec![change.clone()])),
            },
        );
        let budget = |n| Event::SettingSet {
            scope: Scope::Task(id.clone()),
            role: None,
            key: "context_budget".into(),
            value: Value::Number(n),
            by: "person".into(),
        };
        w.apply(&budget(3500));
        let launch = |w: &World, role| w.launch(&GroupId::new("watch"), role, &id, None).unwrap();
        let mut prior = w.snapshot_merge(
            &w.issues[&id],
            &project,
            "49",
            "",
            Some(vec!["watch.rs".into()]),
        );
        prior.issue = IssueId::new("watch", "9");
        prior.title = "Light the lamps".into();
        prior.labels = Some(vec!["lamps".into()]);
        prior.at_ms = 1;
        w.remember(prior.clone(), false);
        assert!(
            !launch(&w, Role::Refiner)
                .brief
                .task
                .contains("earlier merged issues")
        );
        w.apply(&budget(28000));
        let full = launch(&w, Role::Reviewer);
        assert!(
            full.brief
                .task
                .contains("watch#9 — Light the lamps (watch:watch.rs)")
        );
        w.apply(&budget(3500));
        let review = launch(&w, Role::Reviewer);
        let prompt = &review.prompts.fresh;
        let mut related = w.clone();
        related.issues.get_mut(&id).unwrap().labels = prior.labels.clone();
        assert!(
            launch(&related, Role::Refiner)
                .brief
                .task
                .contains("watch#9 — Light the lamps")
        );
        let mut other = prior.clone();
        other.repo = ProjectId::new("guild");
        let mut isolated = w.clone();
        isolated.history.clear();
        isolated.remember(other, false);
        assert!(
            !launch(&isolated, Role::Reviewer)
                .brief
                .task
                .contains("earlier merged issues")
        );
        for n in 10..=21 {
            let mut r = prior.clone();
            r.issue = IssueId::new("watch", n.to_string());
            r.at_ms = n;
            related.remember(r, false);
        }
        let lines = related.related(&related.issues[&id], Role::Refiner, &[]);
        assert_eq!(lines.len(), 10);
        assert!(lines[0].starts_with("watch#21 ") && lines[9].starts_with("watch#11 "));
        assert!(!lines.concat().contains("watch#12 "));
        let short = fit::layout(
            related.evidence(&related.issues[&id], Role::Refiner, None, &[]),
            350,
        )
        .text();
        assert!(
            short.contains("earlier merged issues: ") && short.contains("older entries omitted"),
            "{short}"
        );
        let task = &review.brief.task;
        assert_eq!(prompt.text(), *task);
        assert_eq!(prompt.tokens, task.len().div_ceil(4));
        assert!(prompt.tokens <= 3500 && task.len() <= fit::LIMIT);
        let mut last = 0;
        for text in [
            "round 1, verdict block, checks failed [1]",
            "commits watch#57 cafe..beef",
            "older entries omitted",
            "beef Fix the rota",
            "full patch watch#57 cafe..beef",
            "+Sam Vimes",
            "patch since round 1 watch#57 f00d..beef",
            "+Carrot",
            "added watch.rs:1 fn rota() {}",
        ] {
            last += task[last..]
                .find(text)
                .unwrap_or_else(|| panic!("missing {text}: {task}"));
        }
        for role in [Role::Refiner, Role::Author, Role::Arbiter] {
            let task = launch(&w, role).brief.task;
            assert!(task.contains("verdict block"), "{role:?}");
            assert_eq!(task.contains("+Carrot"), role == Role::Arbiter);
        }
        for (head, expected) in [("f00d", "(empty)"), ("beef", "unavailable: missing commit")] {
            w.issues
                .get_mut(&id)
                .unwrap()
                .heads
                .insert(project.clone(), head.into());
            let request = w.change_request(&w.issues[&id], "review", 2).unwrap();
            let c = Change {
                head: head.into(),
                delta: Some(Err("missing commit".into())),
                patch: Ok("夜".repeat(60000)),
                ..change.clone()
            };
            w.gathered.insert(
                request.key(),
                Gather {
                    request,
                    changes: Some(std::sync::Arc::new(vec![c])),
                },
            );
            let review = launch(&w, Role::Reviewer);
            let task = &review.brief.task;
            assert!(
                task.contains(expected)
                    && task.contains("cut from")
                    && task.contains("fn rota()")
                    && task.len() <= 14000,
                "{expected}"
            );
            assert!(crate::variants::spans_refused(task, &review.spans).is_ok());
        }
        w.apply(&budget(28000));
        an_approved_round(w.clone(), &change);
        w.apply(&budget(1));
        assert!(
            launch(&w, Role::Reviewer)
                .prompts
                .refusal
                .unwrap()
                .contains("context_budget")
        );
    }

    /// The message for round 1 again after angua approved f00d in it.
    fn an_approved_round(mut w: World, change: &crate::prompt::Change) {
        let (id, project) = (crate::runs::tests::watch_12(), change.project.clone());
        let issue = w.issues.get_mut(&id).unwrap();
        issue.heads.insert(project.clone(), "beef".into());
        issue.stage = Stage::InReview { round: 1 };
        issue.round = 1;
        let review = issue.reviews.last_mut().unwrap();
        review.approve = true;
        let mut older = review.clone();
        older.heads.clear();
        let mut stored = serde_json::to_value(&*review).unwrap();
        assert_eq!(stored["heads"]["watch"]["head"], "f00d");
        stored.as_object_mut().unwrap().remove("heads");
        assert_eq!(serde_json::to_value(&older).unwrap(), stored);
        older = serde_json::from_value(stored).unwrap();
        let since = "patch since the approved commit watch#57 f00d..beef:\n";
        let named = "You approved commit f00d, and the commit there now is beef.";
        for (case, shown) in [
            ("approved", Some("+Carrot")),
            ("unread", Some("[unavailable: copy missing]")),
            ("older record", None),
            ("replaced pull request", None),
        ] {
            let mut w = w.clone();
            let issue = w.issues.get_mut(&id).unwrap();
            match case {
                "older record" => *issue.reviews.last_mut().unwrap() = older.clone(),
                "replaced pull request" => {
                    issue.pulls.insert(project.clone(), "58".into());
                }
                _ => {}
            }
            let request = w.change_request(&w.issues[&id], "review", 1).unwrap();
            assert_eq!(request.wants_delta(&project), shown.is_some(), "{case}");
            let read = match case {
                "unread" => request.failed(&project, "copy missing"),
                _ => change.clone(),
            };
            let gather = crate::prompt::Gather {
                request: request.clone(),
                changes: Some(std::sync::Arc::new(vec![read])),
            };
            w.gathered.insert(request.key(), gather);
            let reviewer = &w.agents[&AgentId::new("angua")];
            let said = w
                .continuation(reviewer, &w.issues[&id], Some(1), &[])
                .text();
            assert_eq!(said.contains(named), shown.is_some(), "{case}: {said}");
            assert_eq!(
                said.contains("read only the commits since f00d"),
                shown.is_some(),
                "{case}"
            );
            match shown {
                Some(shown) => assert!(said.contains(&format!("{since}{shown}")), "{said}"),
                None => assert!(!said.contains("patch since"), "{case}: {said}"),
            }
        }
    }

    fn a_reviewer_hears_the_plans_checks_and_its_projects_stage_text_on_every_round() {
        let id = IssueId::new("watch", "7");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Ring the bell at midnight".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(Plan {
            checks: vec![
                Check {
                    done_when: "the bell rings at midnight".into(),
                    proven_by: "the midnight test".into(),
                    state: None,
                },
                Check {
                    done_when: "a bell that jams is rung again and then reported".into(),
                    proven_by: "the jammed bell test".into(),
                    state: None,
                },
            ],
            ..Plan::default()
        });
        let brief = ruled_task(Role::Reviewer, &issue);
        assert!(
            brief.contains("It is issue 7 of ankh-morpork/watch in its tracker."),
            "{brief}"
        );
        assert!(
            brief.contains("2. a bell that jams is rung again and then reported (shown by: "),
            "{brief}"
        );
        let notes = watch_notes(Role::Reviewer, &id);
        let said = &notes[0].1;
        assert!(
            said.contains("Judge the pull request against the issue's done-when and the plan."),
            "{said}"
        );
        let again = next_round(&issue, 2, &[], &notes);
        assert!(brief.contains(&format!("{WATCH_RULES}{said}")), "{brief}");
        assert!(
            !again.contains(WATCH_RULES),
            "a running reviewer has its stage's text in its brief: {again}"
        );
        let shared = hold_to_the_issue(&id);
        assert!(brief.contains(&shared), "{brief}");
        assert!(again.contains(&shared), "{again}");
        assert!(again.contains("review round 2"), "{again}");
        let bare = lamp_task(Role::Reviewer, &issue);
        for text in [&bare, &next_round(&issue, 2, &[], &[])] {
            assert!(!text.contains(WATCH_RULES), "{text}");
        }
        assert!(
            again.ends_with(
                "Then run: temet-work review watch#7 approve\n\
                 or: temet-work review watch#7 block \"<what is still wrong>\" [\"<what else>\" ...] \
                 [--failed N ...]\n\
                 On a block, give --failed N for each check that does not hold; a check you leave \
                 unnamed counts as passed. An approve passes every check and takes no --failed."
            ),
            "{again}"
        );
        issue.round = 2;
        issue.preparation.updates.insert(
            id.project.clone(),
            crate::stage_check::Update {
                merged: vec!["beef Mend the bell".into()],
                omitted: 2,
                ..Default::default()
            },
        );
        let text = next_round(&issue, 2, &[], &[]);
        assert!(
            text.contains("beef Mend the bell") && text.contains("2 more commits"),
            "{text}"
        );
    }

    fn a_reviewer_is_told_the_checks_and_the_points_of_the_round_before_by_number() {
        let mut issue = lamp_issue();
        issue.plan = Some(Plan {
            checks: vec![
                Check::new("a lamp with no oil is refused", "the dry lamp test"),
                Check::new(
                    "a refused lamp is listed under Problems",
                    "the problems test",
                ),
            ],
            ..Plan::default()
        });
        issue.stage = crate::model::Stage::InReview { round: 2 };
        issue.round = 2;
        issue.reviews = vec![crate::model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round: 1,
            reviewer: Some(AgentId::new("reviewer-3")),
            approve: false,
            points: vec!["the wick is untrimmed".into(), "the glass is sooty".into()],
            replies: vec!["trimmed it".into()],
            states: Vec::new(),
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        }];
        let numbered = "The plan's checks, numbered as --failed takes them:\n\
                        1. a lamp with no oil is refused (shown by: the dry lamp test)\n\
                        2. a refused lamp is listed under Problems (shown by: the problems test)\n\
                        Review round 1 blocked on these points, numbered as --open takes them:\n\
                        1. the wick is untrimmed\n   The author's reply: trimmed it\n\
                        2. the glass is sooty\n   The author's reply: none on record\n";
        let how = "or: temet-work review watch#31 block \"<what is still wrong>\" [\"<what else>\" ...] \
                   [--failed N ...] [--open N ...]\n\
                   On a block, give --failed N for each check that does not hold; a check you leave \
                   unnamed counts as passed. Give --open N for each point of review round 1 that is \
                   still not dealt with: it stays open and joins your block's points, so the author \
                   fixes it again and the next round judges it again. Every point you leave unnamed \
                   counts as resolved, and a block may consist of kept points alone. An approve passes \
                   every check and resolves every point, and takes neither --failed nor --open.";
        let again = next_round(&issue, 2, &[], &[]);
        assert!(again.contains(numbered), "{again}");
        assert!(again.ends_with(how), "{again}");
        let brief = lamp_task(Role::Reviewer, &issue);
        assert!(brief.contains(numbered), "{brief}");
        assert!(
            before_stop(&brief).ends_with(&how.replace("<what is still wrong>", "<what to fix>")),
            "{brief}"
        );
    }

    #[test]
    fn an_arbiter_hears_the_checks_and_the_rounds_that_fit_the_last_cut_between_characters() {
        an_arbiter_hears_the_plans_checks_the_issue_and_its_projects_stage_text();
        an_arbiters_rounds_take_the_room_the_rest_of_its_brief_leaves();
        a_last_round_too_long_for_an_arbiters_brief_is_cut_between_characters();
    }

    fn an_arbiter_hears_the_plans_checks_the_issue_and_its_projects_stage_text() {
        let id = IssueId::new("watch", "12");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Shut the gate at dusk".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(Plan {
            checks: vec![
                Check {
                    done_when: "the gate shuts at dusk".into(),
                    proven_by: "the dusk test".into(),
                    state: None,
                },
                Check {
                    done_when: "a gate that sticks is tried again and then reported".into(),
                    proven_by: "the stuck gate test".into(),
                    state: None,
                },
            ],
            ..Plan::default()
        });
        let task = |role| ruled_task(role, &issue);
        let brief = task(Role::Arbiter);
        for line in [
            "It is issue 12 of ankh-morpork/watch in its tracker.",
            "The plan's checks:\n\
             - the gate shuts at dusk (shown by: the dusk test)\n\
             - a gate that sticks is tried again and then reported (shown by: the stuck gate \
             test)\n",
            "run temet-work issue watch#12, which prints the issue's text from its tracker.",
            WATCH_RULES,
        ] {
            assert!(brief.contains(line), "missing {line:?} in:\n{brief}");
        }
        assert!(
            !lamp_task(Role::Arbiter, &issue).contains(WATCH_RULES),
            "the rules are the project's"
        );
        let again = next_round(&issue, 2, &[], &[]);
        assert!(
            again.contains("run temet-work issue watch#12, which prints"),
            "{again}"
        );
        let shared = hold_to_the_issue(&id);
        for text in [&task(Role::Reviewer), &again, &brief] {
            assert!(text.contains(&shared), "{text}");
        }
        assert!(
            before_stop(&brief).ends_with(
                "Then run, with one line per disputed point, in its order: temet-work rule \
                 watch#12 \"1 upheld: <why>\" \"2 rejected: <why>\" ...\n\
                 With no point upheld it merges; the author fixes the upheld points only, and the \
                 change merges once CI passes, with no review after it."
            ),
            "{brief}"
        );
    }

    /// A synced issue of ankh-morpork/watch. Its text stays there, so its title
    /// carries the point a plan could depart from.
    fn lamp_issue() -> Issue {
        let id = IssueId::new("watch", "31");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "A lamp with no oil: refuse it, or list it under Problems".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        world.issues[&id].clone()
    }

    fn lamp_task(role: Role, issue: &Issue) -> String {
        write(
            role,
            issue,
            Some("ankh-morpork/watch"),
            &[],
            Workplace::default(),
            &[],
            &[],
        )
        .task
    }

    #[test]
    fn every_brief_says_to_record_choices_stop_when_told_and_how_to_reach_the_issues_agents() {
        the_refiner_author_and_reviewer_are_told_to_record_choices_and_carry_on();
        every_brief_says_to_stop_when_a_person_says_so_before_the_kept_rules();
        each_role_of_an_issue_is_told_how_to_reach_the_others_of_that_issue_only();
        a_reminder_names_the_step_command_and_how_to_reach_the_issues_agents();
    }

    fn the_refiner_author_and_reviewer_are_told_to_record_choices_and_carry_on() {
        let issue = lamp_issue();
        let mut reviewed = issue.clone();
        reviewed.stage = Stage::InReview { round: 1 };
        let mut ruling = issue.clone();
        ruling.stage = Stage::Arbitration { round: 3 };
        let world = investigating();
        let looking = Investigating {
            formats: Vec::new(),
            group: &world.groups[&GroupId::new("watch")],
            covered: Vec::new(),
            closed: Vec::new(),
            notes: Vec::new(),
            milestone: None,
        };
        let investigator = investigate(&looking, Workplace::default(), &[]).task;
        for (role, brief) in [
            ("refiner", lamp_task(Role::Refiner, &issue)),
            ("author", lamp_task(Role::Author, &issue)),
            ("reviewer", lamp_task(Role::Reviewer, &reviewed)),
        ] {
            for said in [
                "When you choose between options a person might weigh differently, such as an \
                 approach, a dependency or a scope cut, record the choice; not every step is one.",
                "temet-work choose watch#31 --question \"<what you decided>\" --option \
                 \"<one option>\" --option \"<another>\" --took \"<the option you took, as \
                 written>\" --why \"<why>\" --cost low|medium|high\n",
                "Recording it does not stop you: carry on with your work at once.",
            ] {
                assert!(brief.contains(said), "{role}: {said}\n{brief}");
            }
        }
        for (role, brief) in [
            ("arbiter", lamp_task(Role::Arbiter, &ruling)),
            ("investigator", investigator),
        ] {
            assert!(!brief.contains("temet-work choose"), "{role}: {brief}");
            assert!(!brief.contains("record the choice"), "{role}: {brief}");
        }
    }

    /// `watch#12` with its arbiter due after `reviews`.
    fn gate_in_arbitration(reviews: Vec<crate::model::Review>) -> World {
        let id = IssueId::new("watch", "12");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Shut the gate at dusk".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let issue = world.issues.get_mut(&id).expect("synced");
        let round = reviews.last().map_or(0, |r| r.round);
        issue.stage = Stage::Arbitration { round };
        issue.round = round;
        issue.reviews = reviews;
        world
    }

    /// A block of `round` whose `points` have had no reply.
    fn block_of(round: u8, points: Vec<String>) -> crate::model::Review {
        crate::model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round,
            reviewer: None,
            approve: false,
            states: vec![crate::model::PointState::Open; points.len()],
            points,
            replies: Vec::new(),
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        }
    }

    /// The arbiter's brief on `watch#12` and what `temet-work issue` prints of it.
    fn arbiters_brief_and_view(world: &World) -> (String, String) {
        let id = IssueId::new("watch", "12");
        let brief = lamp_task(Role::Arbiter, &world.issues[&id]);
        let unread = Err("not read here".into());
        let view = crate::text::issue(world, &id, &unread).expect("known");
        (brief, view)
    }

    /// Asserts that `text` holds each of `parts`, each after the one before.
    fn in_order<'a>(text: &str, parts: impl IntoIterator<Item = &'a str>) {
        let mut at = 0;
        for part in parts {
            let found = text[at..]
                .find(part)
                .unwrap_or_else(|| panic!("missing, or out of order: {part:.40}"));
            at += found + part.len();
        }
    }

    /// `n` texts of 2 KB each, no two alike, each starting with `what` and its
    /// number.
    fn two_kb(what: &str, n: usize) -> Vec<String> {
        (1..=n)
            .map(|i| {
                let head = format!("{what} {i}: ");
                format!("{head}{}", "x".repeat(2048 - head.len()))
            })
            .collect()
    }

    /// Ten blocks of six points of 2 KB, each but the last with a 2 KB reply to
    /// each point.
    fn ten_rounds() -> Vec<crate::model::Review> {
        (1..=10)
            .map(|round| {
                let mut r = block_of(round, two_kb(&format!("point of round {round}"), 6));
                if round < 10 {
                    r.replies = two_kb(&format!("reply of round {round}"), 6);
                }
                r
            })
            .collect()
    }

    /// A plan with a check for each of `done`.
    fn plan_of(done: Vec<String>) -> Plan {
        Plan {
            checks: done
                .into_iter()
                .map(|d| Check::new(d, "the gate test"))
                .collect(),
            ..Plan::default()
        }
    }

    /// What a brief or message cuts short of `watch#n` points to.
    fn pointer(n: u8) -> String {
        format!(" (cut here; temet-work issue watch#{n} prints it whole)")
    }

    /// The review rounds an arbiter's brief lists, and how many it lists.
    fn rounds_listed(brief: &str) -> (&str, usize) {
        let (_, rounds) = brief.split_once("Review rounds:\n").expect("rounds");
        let (rounds, _) = rounds
            .split_once("  The points of round")
            .expect("their end");
        let listed = rounds.lines().filter(|l| l.starts_with("  Round ")).count();
        (rounds, listed)
    }

    fn an_arbiters_rounds_take_the_room_the_rest_of_its_brief_leaves() {
        let id = IssueId::new("watch", "12");
        let reviews = ten_rounds();
        let world = gate_in_arbitration(reviews.clone());
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(plan_of(vec!["the gate shuts at dusk".into()]));
        let alone = lamp_task(Role::Arbiter, &issue);
        assert!(alone.len() <= fit::LIMIT, "{} bytes", alone.len());
        let (rounds, many) = rounds_listed(&alone);
        assert!(rounds.len() > 49_152, "{} bytes", rounds.len());
        assert!(many > 2, "{many} rounds");
        assert!(
            rounds.starts_with(&format!(
                "  {} earlier rounds are left out here; temet-work issue watch#12 lists every \
                 round whole.\n  Round {}: blocked\n",
                10 - many,
                11 - many
            )),
            "{rounds:.300}"
        );
        let cut = |text: &str| format!("{}{}", &text[..fit::ITEM_CHARS], pointer(12));
        for text in reviews[10 - many..]
            .iter()
            .flat_map(|r| r.points.iter().chain(&r.replies))
        {
            assert!(alone.contains(&cut(text)), "missing {text:.40}");
        }
        assert!(!alone.contains(&reviews[9 - many].points[0][..40]));

        issue.plan = Some(plan_of(two_kb("check", 40)));
        let rules = two_kb("rule", 40);
        let crowded = write(
            Role::Arbiter,
            &issue,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        assert!(crowded.len() <= fit::LIMIT, "{} bytes", crowded.len());
        let (rounds, few) = rounds_listed(&crowded);
        assert!(few < many, "{few} of {many}");
        assert!(
            rounds.starts_with(&format!(
                "  {} earlier rounds are left out here; temet-work issue watch#12 lists every \
                 round whole.\n",
                10 - few
            )),
            "{rounds:.300}"
        );
        assert!(rounds.contains("  Round 10: blocked\n"), "{rounds:.300}");
        assert!(!crowded.contains("rules are left out"), "{crowded}");

        let mut two = gate_in_arbitration(reviews[8..].to_vec()).issues[&id].clone();
        two.plan = issue.plan.clone();
        let brief = write(
            Role::Arbiter,
            &two,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        assert!(
            brief.contains("  1 earlier round is left out here; temet-work issue watch#12 "),
            "{brief}"
        );

        let (_, view) = arbiters_brief_and_view(&world);
        assert!(view.len() > 131_072, "{} bytes", view.len());
        assert!(!view.contains("left out"), "{view:.200}");
        for r in &reviews {
            assert!(view.contains(&format!("Round {}: blocked", r.round)));
            in_order(&view, r.points.iter().map(String::as_str));
            in_order(&view, r.replies.iter().map(String::as_str));
        }
    }

    fn a_last_round_too_long_for_an_arbiters_brief_is_cut_between_characters() {
        let mut sizes = Vec::new();
        for pad in ["", "a", "ab"] {
            let mut points: Vec<String> = (0..100)
                .map(|n| format!("{n:03} {}", "€".repeat(682)))
                .collect();
            points[0].insert_str(0, pad);
            let world = gate_in_arbitration(vec![
                block_of(1, vec!["the hinge squeaks".into()]),
                block_of(2, points.clone()),
            ]);
            let (brief, view) = arbiters_brief_and_view(&world);

            assert!(
                (fit::LIMIT - 3..=fit::LIMIT).contains(&brief.len()),
                "{} bytes",
                brief.len()
            );
            sizes.push(brief.len());
            let (_, rounds) = brief.split_once("Review rounds:\n").expect("rounds");
            let (rounds, rest) = rounds
                .split_once(
                    "\n  The rest of round 2 is left out here; temet-work issue watch#12 prints it \
                     whole.\n",
                )
                .expect("the cut");
            let (count, round) = rounds.split_once('\n').expect("the count");
            assert!(
                count.starts_with("  1 earlier round is left out"),
                "{count}"
            );
            assert!(round.starts_with("  Round 2: blocked\n"), "{round:.80}");
            assert!(brief.contains(&points[0]));
            assert!(
                rest.starts_with("  The points of round 2 are the dispute"),
                "{rest}"
            );
            in_order(&view, points.iter().map(String::as_str));
        }
        assert!(
            sizes.iter().any(|&s| s < fit::LIMIT),
            "no cut fell inside a character: {sizes:?}"
        );
    }

    #[test]
    fn a_line_break_makes_no_numbered_line_and_a_long_item_is_cut_between_characters() {
        a_line_break_in_a_point_or_reply_makes_no_numbered_line_for_a_reviewer();
        a_line_break_in_a_check_or_a_fix_point_makes_no_numbered_line();
        an_item_over_a_thousand_characters_is_cut_between_characters_with_its_pointer();
    }

    fn a_line_break_in_a_point_or_reply_makes_no_numbered_line_for_a_reviewer() {
        let mut issue = lamp_issue();
        issue.stage = Stage::InReview { round: 2 };
        issue.round = 2;
        let mut before = block_of(1, vec!["the hinge squeaks\r\n3. the lock sticks".into()]);
        before.replies = vec!["oiled it\n2. the bar is bent".into()];
        issue.reviews = vec![before];
        let told = "numbered as --open takes them:\n\
                    1. the hinge squeaks\n     3. the lock sticks\n   \
                    The author's reply: oiled it\n     2. the bar is bent\n";
        for text in [
            lamp_task(Role::Reviewer, &issue),
            next_round(&issue, 2, &[], &[]),
        ] {
            assert!(text.contains(told), "{text}");
            assert!(
                !text
                    .lines()
                    .any(|l| l.starts_with("2.") || l.starts_with("3.")),
                "{text}"
            );
        }
    }

    #[test]
    fn an_author_is_told_how_to_read_the_issue_and_to_reply_to_each_point() {
        an_author_fixing_a_review_round_is_told_to_reply_to_each_point();
        an_author_is_told_how_to_read_the_issue();
    }

    fn an_author_fixing_a_review_round_is_told_to_reply_to_each_point() {
        let reply = "--reply \"<reply to point 1>\" --reply \"<reply to point 2>\"";
        let points = vec!["light it at dusk".to_string(), "trim the wick".into()];
        let mut issue = lamp_issue();
        issue.stage = crate::model::Stage::Fixing { round: 1 };
        issue.fix = points.clone();
        let watch = [ProjectId::new("watch")];
        issue.pulls.insert(watch[0].clone(), "57".into());
        issue.reviews = vec![crate::model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round: 1,
            reviewer: Some(AgentId::new("reviewer-3")),
            approve: false,
            points: points.clone(),
            replies: Vec::new(),
            states: Vec::new(),
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        }];
        let told = fixes(&issue, &watch, &points);
        assert!(
            told.starts_with(
                "temet-work: Review round 1 blocked watch#31. Fix each of its points:\n\
                 1. light it at dusk\n\
                 2. trim the wick\n\
                 Then push and run this, with one reply for each point, in this order, saying \
                 what you did about it or why you did not:\n"
            ),
            "{told}"
        );
        assert!(
            told.ends_with(&format!(
                "temet-work ready watch#31 {reply}\nA ready without one reply for each point is refused."
            )),
            "{told}"
        );
        let brief = lamp_task(Role::Author, &issue);
        for line in [
            "Your ready answers review round 1, so it takes one reply for each of that round's \
             points, in this order, saying what you did about it or why you did not:\n\
             1. light it at dusk\n2. trim the wick\n",
            &format!("run: temet-work ready watch#31 <pull request number> {reply}"),
        ] {
            assert!(brief.contains(line), "missing {line:?} in:\n{brief}");
        }
        let ruling = ["the wick must be trimmed by hand".to_string()];
        let told = fixes(&issue, &watch, &ruling);
        assert!(
            told.contains(
                "Fix these, from the review or the checks:\n\
                 - the wick must be trimmed by hand\n\
                 Then push and run this, with one reply for each point of review round 1, in this \
                 order, saying what you did about it or why you did not:\n\
                 1. light it at dusk\n2. trim the wick\n"
            ),
            "{told}"
        );
        issue.reviews[0].replies = vec!["lit".into(), "trimmed".into()];
        issue.fix_keeps_round = true;
        let brief = lamp_task(Role::Author, &issue);
        assert!(!brief.contains("--reply"), "{brief}");
        let told = fixes(&issue, &watch, &["CI check lint failed".into()]);
        assert_eq!(
            told,
            "temet-work: Fix these, from the review or the checks:\n- CI check lint failed\n\
             Then push and run: temet-work ready watch#31"
        );
    }

    fn an_author_is_told_how_to_read_the_issue() {
        let brief = lamp_task(Role::Author, &lamp_issue());
        assert!(
            brief.contains(
                "Read the issue's own text: run temet-work issue watch#31, which prints the \
                 issue's text from its tracker."
            ),
            "{brief}"
        );
    }

    /// The author's task on an issue of `held` folders and `pulls` pull requests,
    /// with one check in its plan: an issue being fixed when it has pull requests,
    /// else one being worked on.
    fn author_task(held: &[(&str, &str)], pulls: &[(&str, &str, &str, bool)]) -> String {
        let stage = if pulls.is_empty() {
            Stage::Working
        } else {
            Stage::Fixing { round: 1 }
        };
        author_task_in(stage, held, pulls)
    }

    /// [`author_task`] on an issue in `stage`, with a point to fix when that is
    /// `Fixing`.
    fn author_task_in(
        stage: Stage,
        held: &[(&str, &str)],
        pulls: &[(&str, &str, &str, bool)],
    ) -> String {
        let pulls: Vec<Pulled> = pulls
            .iter()
            .map(|(project, repo, number, merged)| Pulled {
                project: ProjectId::new(*project),
                repo: (*repo).into(),
                number: (*number).into(),
                merged: *merged,
                branch: None,
                closed: false,
                several: pulls.len() > 1,
            })
            .collect();
        author_task_of(stage, held, &pulls)
    }

    /// [`author_task_in`] with the pull requests given whole, branch and all.
    fn author_task_of(stage: Stage, held: &[(&str, &str)], pulls: &[Pulled]) -> String {
        let mut issue = lamp_issue();
        issue.plan = Some(Plan {
            checks: vec![Check::new("a dry lamp is refused", "the dry lamp test")],
            ..Plan::default()
        });
        issue.stage = stage;
        if matches!(issue.stage, Stage::Fixing { .. }) {
            issue.fix = vec!["CI check tests failed".into()];
            issue.fix_keeps_round = true;
        }
        let held = held
            .iter()
            .map(|(project, repo)| Held {
                project: ProjectId::new(*project),
                repo: (*repo).into(),
                path: format!("/srv/{project}"),
            })
            .collect();
        write(
            Role::Author,
            &issue,
            Some("ankh-morpork/watch"),
            &[],
            Workplace {
                held,
                ..Workplace::default()
            },
            pulls,
            &[],
        )
        .task
    }

    /// `task`, a brief on watch#31 for `role`, without the parts saying how to
    /// work with the issue's other agents and how to record notes, which it
    /// must hold.
    fn without_how_to_note(task: String, role: Role) -> String {
        let id = IssueId::new("watch", "31");
        let mut task = task;
        for part in [
            working_together(&id, role),
            reading_thread(&id, role),
            recording_notes(&id, role),
        ] {
            let Some(Part::Whole(how)) = part.into_iter().next() else {
                panic!("{role:?} works with the others and records notes");
            };
            assert!(task.contains(&how), "{task}");
            task = task.replacen(&how, "", 1);
        }
        task
    }

    const TWO_HELD: [(&str, &str); 2] = [
        ("watch", "ankh-morpork/watch"),
        ("clacks", "ankh-morpork/clacks"),
    ];

    #[test]
    fn an_author_opens_a_pull_request_only_where_the_issue_has_none_and_is_told_each_branch() {
        the_first_authors_brief_asks_for_a_new_pull_request();
        a_new_author_is_given_the_issues_pull_request_and_told_not_to_open_another();
        a_new_author_is_given_every_pull_request_and_pushes_to_those_not_merged();
        a_new_author_opens_a_pull_request_only_where_the_issue_has_none();
        the_pull_requests_not_the_stage_decide_what_an_author_is_told_to_open();
        an_author_is_told_its_pull_requests_branch_and_how_to_check_it_out();
    }

    fn the_first_authors_brief_asks_for_a_new_pull_request() {
        assert_eq!(
            before_stop(&without_how_to_note(
                author_task(&TWO_HELD[..1], &[]),
                Role::Author
            )),
            "temet-work: Work on watch#31: A lamp with no oil: refuse it, or list it under Problems. It is issue \
             31 of ankh-morpork/watch in its tracker.\n\
             Read the issue's own text: run temet-work issue watch#31, which prints the issue's text \
             from its tracker.\n\
             This folder is yours until the change merges. Make a branch, change the code and open a \
             pull request.\n\
             When you choose between options a person might weigh differently, such as an approach, \
             a dependency or a scope cut, record the choice; not every step is one. Run:\n\
             temet-work choose watch#31 --question \"<what you decided>\" --option \"<one option>\" \
             --option \"<another>\" --took \"<the option you took, as written>\" --why \"<why>\" \
             --cost low|medium|high\n\
             The cost is what overturning it would cost: low when nothing done is thrown away, medium \
             when some work is done again, high when the loop cannot take back what it led to. Its \
             point is the issue's merge, after which overturning it costs more. A person may \
             overturn it later. Recording it does not stop you: carry on with your work at once.\n\
             The plan's checks, each to hold before you finish:\n\
             - a dry lamp is refused (shown by: the dry lamp test)\n\
             When the pull request is open and every check holds, run: temet-work ready watch#31 \
             <pull request number>"
        );
        assert_eq!(
            before_stop(&without_how_to_note(
                author_task(&TWO_HELD, &[]),
                Role::Author
            )),
            "temet-work: Work on watch#31: A lamp with no oil: refuse it, or list it under Problems. It is issue \
             31 of ankh-morpork/watch in its tracker.\n\
             Read the issue's own text: run temet-work issue watch#31, which prints the issue's text \
             from its tracker.\n\
             This folder is yours until the change merges. Make a branch, change the code and open a \
             pull request.\n\
             This change spans several repositories. You hold a folder in each; you start in the \
             first:\n\
             - watch (ankh-morpork/watch): /srv/watch\n\
             - clacks (ankh-morpork/clacks): /srv/clacks\n\
             Make the branch and open the pull requests yourself: use the same branch name in every \
             repository and open one pull request in each.\n\
             When you choose between options a person might weigh differently, such as an approach, \
             a dependency or a scope cut, record the choice; not every step is one. Run:\n\
             temet-work choose watch#31 --question \"<what you decided>\" --option \"<one option>\" \
             --option \"<another>\" --took \"<the option you took, as written>\" --why \"<why>\" \
             --cost low|medium|high\n\
             The cost is what overturning it would cost: low when nothing done is thrown away, medium \
             when some work is done again, high when the loop cannot take back what it led to. Its \
             point is the issue's merge, after which overturning it costs more. A person may \
             overturn it later. Recording it does not stop you: carry on with your work at once.\n\
             The plan's checks, each to hold before you finish:\n\
             - a dry lamp is refused (shown by: the dry lamp test)\n\
             When the pull request is open and every check holds, run: temet-work ready watch#31 \
             watch=<pull request number> clacks=<pull request number>"
        );
    }

    fn a_new_author_is_given_the_issues_pull_request_and_told_not_to_open_another() {
        for held in [&TWO_HELD[..0], &TWO_HELD[..1]] {
            let task = author_task(held, &[("watch", "ankh-morpork/watch", "57", false)]);
            assert!(
                task.contains(
                    "The issue already has a pull request:\n\
                     - watch (ankh-morpork/watch): pull request 57\n\
                     Push your fixes to that pull request's branch. Do not open another pull request.\n\
                     Earlier work on it came back with these to fix first:\n\
                     - CI check tests failed\n"
                ),
                "{task}"
            );
            assert!(!task.contains("open a pull request"), "{task}");
            assert!(!task.contains("<pull request number>"), "{task}");
            assert!(
                before_stop(&task).ends_with(
                    "When your fixes are pushed and every check holds, run: temet-work ready watch#31"
                ),
                "{task}"
            );
        }
    }

    fn a_new_author_is_given_every_pull_request_and_pushes_to_those_not_merged() {
        let task = author_task(
            &TWO_HELD,
            &[
                ("watch", "ankh-morpork/watch", "57", true),
                ("clacks", "ankh-morpork/clacks", "12", false),
            ],
        );
        assert!(
            task.contains(
                "The issue already has pull requests:\n\
                 - watch (ankh-morpork/watch): pull request 57 (merged already)\n\
                 - clacks (ankh-morpork/clacks): pull request 12\n\
                 Push your fixes to the branch of each one not marked (merged already). Do not open \
                 another pull request.\n"
            ),
            "{task}"
        );
        assert!(!task.contains("open one pull request in each"), "{task}");
        assert!(!task.contains("open a pull request"), "{task}");
        assert!(!task.contains("<pull request number>"), "{task}");
        assert!(
            before_stop(&task).ends_with("run: temet-work ready watch#31"),
            "{task}"
        );

        let task = author_task(
            &TWO_HELD,
            &[
                ("watch", "ankh-morpork/watch", "57", false),
                ("clacks", "ankh-morpork/clacks", "12", false),
            ],
        );
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57\n\
                 - clacks (ankh-morpork/clacks): pull request 12\n\
                 Push your fixes to each pull request's branch. Do not open another pull request.\n"
            ),
            "{task}"
        );
    }

    fn a_new_author_opens_a_pull_request_only_where_the_issue_has_none() {
        let task = author_task(&TWO_HELD, &[("watch", "ankh-morpork/watch", "57", false)]);
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57\n\
                 Push your fixes to that pull request's branch. Do not open another pull request in a \
                 repository that has one, merged or not.\n\
                 Open a pull request only where the issue has none yet: clacks \
                 (ankh-morpork/clacks). Use the same branch name there as in the other \
                 repositories.\n"
            ),
            "{task}"
        );
        assert!(!task.contains("open one pull request in each"), "{task}");
        assert!(
            before_stop(&task)
                .ends_with("run: temet-work ready watch#31 clacks=<pull request number>"),
            "{task}"
        );

        let task = author_task(&TWO_HELD, &[("watch", "ankh-morpork/watch", "57", true)]);
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57 (merged already)\n\
                 Push your fixes to the branch of each one not marked (merged already). Do not open \
                 another pull request in a repository that has one, merged or not.\n"
            ),
            "{task}"
        );
    }

    fn the_pull_requests_not_the_stage_decide_what_an_author_is_told_to_open() {
        let pulls = [("watch", "ankh-morpork/watch", "57", false)];
        let task = author_task_in(Stage::Working, &TWO_HELD[..1], &pulls);
        assert!(
            task.contains(
                "The issue already has a pull request:\n\
                 - watch (ankh-morpork/watch): pull request 57\n\
                 Push your fixes to that pull request's branch. Do not open another pull request.\n"
            ),
            "{task}"
        );
        assert!(!task.contains("open a pull request"), "{task}");
        assert!(
            before_stop(&task).ends_with("run: temet-work ready watch#31"),
            "{task}"
        );

        for held in [&TWO_HELD[..1], &TWO_HELD[..]] {
            let first = author_task_in(Stage::Working, held, &[]);
            assert_eq!(
                author_task_in(Stage::Fixing { round: 1 }, held, &[]),
                first.replace(
                    "When you choose between options",
                    "Earlier work on it came back with these to fix first:\n\
                     - CI check tests failed\n\
                     When you choose between options"
                )
            );
        }
    }

    /// Pull request `number` in `project` of the `TWO_HELD` repositories, open,
    /// on `branch` when one is given.
    fn pulled(project: &str, number: &str, branch: Option<&str>) -> Pulled {
        Pulled {
            project: ProjectId::new(project),
            repo: format!("ankh-morpork/{project}"),
            number: number.into(),
            merged: false,
            branch: branch.map(Into::into),
            closed: false,
            several: false,
        }
    }

    fn an_author_is_told_its_pull_requests_branch_and_how_to_check_it_out() {
        let night = Some("watch-12-night-shift");
        let fixing = Stage::Fixing { round: 1 };
        for held in [&TWO_HELD[..0], &TWO_HELD[..1]] {
            let task = author_task_of(fixing, held, &[pulled("watch", "57", night)]);
            assert!(
                task.contains(
                    "The issue already has a pull request:\n\
                     - watch (ankh-morpork/watch): pull request 57, branch watch-12-night-shift\n\
                     Check out its branch first: git fetch, then git switch watch-12-night-shift. \
                     Push your fixes to that pull request's branch. Do not open another pull \
                     request.\n"
                ),
                "{task}"
            );
            let at = |s: &str| task.find(s).unwrap_or_else(|| panic!("no {s:?} in {task}"));
            assert!(at("git fetch") < at("git switch watch-12-night-shift"));
            assert!(at("git switch watch-12-night-shift") < at("Push your fixes"));
            assert!(
                before_stop(&task).ends_with("run: temet-work ready watch#31"),
                "{task}"
            );
        }

        let task = author_task_of(
            fixing,
            &TWO_HELD,
            &[
                pulled("watch", "57", night),
                pulled("clacks", "12", Some("watch-12-semaphore")),
            ],
        );
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57, branch watch-12-night-shift\n\
                 - clacks (ankh-morpork/clacks): pull request 12, branch watch-12-semaphore\n\
                 Check out each branch first: in the folder of watch, git fetch, then git switch \
                 watch-12-night-shift; in the folder of clacks, git fetch, then git switch \
                 watch-12-semaphore. Push your fixes to each pull request's branch."
            ),
            "{task}"
        );

        let closed = Pulled {
            closed: true,
            ..pulled("watch", "57", night)
        };
        let task = author_task_of(fixing, &TWO_HELD[..1], std::slice::from_ref(&closed));
        assert!(
            task.contains(
                "- watch (ankh-morpork/watch): pull request 57, branch watch-12-night-shift (closed \
                 without merging)\n\
                 Pull request 57 was closed without merging: reopen it if its branch still exists, \
                 or open a new pull request. If its branch still exists, a new one can start from \
                 it: git fetch, then git switch watch-12-night-shift.\n"
            ),
            "{task}"
        );
        for not in [
            "Push your fixes",
            "Do not open another pull request",
            "Check out its",
        ] {
            assert!(!task.contains(not), "{not:?} in {task}");
        }
        assert!(
            before_stop(&task).ends_with(
                "When the pull request is open and every check holds, run: temet-work ready \
                 watch#31 <pull request number>"
            ),
            "{task}"
        );

        for pulls in [
            vec![pulled("watch", "57", None)],
            vec![Pulled {
                branch: None,
                ..closed
            }],
        ] {
            let task = author_task_of(fixing, &TWO_HELD[..1], &pulls);
            for not in [
                ", branch",
                "branch ,",
                "git switch",
                "branch,",
                "start from",
            ] {
                assert!(!task.contains(not), "{not:?} in {task}");
            }
            assert!(
                task.contains("- watch (ankh-morpork/watch): pull request 57"),
                "{task}"
            );
            let reopen = "Pull request 57 was closed without merging: reopen it if its branch \
                          still exists, or open a new pull request.\n";
            assert_eq!(task.contains(reopen), pulls[0].closed, "{task}");
        }
    }

    fn each_role_of_an_issue_is_told_how_to_reach_the_others_of_that_issue_only() {
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let task = write(
                role,
                &lamp_issue(),
                None,
                &[],
                Workplace::default(),
                &[],
                &[],
            )
            .task;
            for said in [
                format!("You are the {} of watch#31.", role.name()),
                "Agents of other issues and the project's other sessions are not part of it."
                    .to_string(),
                "temet-work tell watch#31 ".to_string(),
                "temet-work ask watch#31 ROLE -".to_string(),
                "temet-work answer watch#31 N -".to_string(),
            ] {
                assert!(task.contains(&said), "{role:?} is told {said:?}:\n{task}");
            }
            assert!(
                !task.contains(&format!("{}|", role.name()))
                    && !task.contains(&format!("|{} ", role.name())),
                "{role:?} is not offered itself"
            );
        }
    }

    /// watch#31 in review round 1, its pull request 57 at `head`.
    fn lamp_in_review(head: &str) -> Issue {
        let mut issue = lamp_issue();
        issue.stage = Stage::InReview { round: 1 };
        issue.round = 1;
        issue.pulls.insert(ProjectId::new("watch"), "57".into());
        issue.heads.insert(ProjectId::new("watch"), head.into());
        issue
    }

    /// The text that tells an author in review how it answers a point.
    const PUSH_NOW: &str = "When a reviewer's point shows the work must change, change it now: \
        commit and push to the pull request, then tell the reviewer what changed, by point \
        (temet-work tell watch#31 reviewer -). Do not run temet-work ready: the issue is already \
        in review, and its reviewer judges the commit once you push it.";

    #[test]
    fn an_author_working_while_its_issue_is_in_review_pushes_and_runs_no_ready() {
        an_author_told_or_resumed_while_its_issue_is_in_review_pushes_and_runs_no_ready();
        an_author_fixing_ci_on_a_commit_pushed_in_review_pushes_again_and_runs_no_ready();
    }

    fn an_author_told_or_resumed_while_its_issue_is_in_review_pushes_and_runs_no_ready() {
        let issue = lamp_in_review("c0ffee");
        let point = crate::model::Message {
            n: 1,
            issue: issue.id.clone(),
            from: crate::ids::AgentId::new("reviewer-1"),
            from_role: Role::Reviewer,
            to: Role::Author,
            text: "The rota skips Sam Vimes on Hogswatch night; take him from the list".into(),
            at: 0,
            heard_by: None,
            change: None,
            not_heard: None,
            peer: None,
        };
        let resumed = called(Role::Author, &issue, &[&point]);
        assert!(resumed.contains(PUSH_NOW), "{resumed}");
        assert!(resumed.contains(&told(&point)), "{resumed}");
        assert!(!resumed.contains("needs nothing more of you"), "{resumed}");
        let typed = told_on(&issue, &point);
        assert!(
            typed.starts_with(&marked(told(&point))) && typed.contains(PUSH_NOW),
            "{typed}"
        );
        let mut fixing = issue.clone();
        fixing.stage = Stage::Fixing { round: 1 };
        assert!(!told_on(&fixing, &point).contains(PUSH_NOW));
        assert!(!called(Role::Author, &fixing, &[&point]).contains(PUSH_NOW));
        let to_reviewer = crate::model::Message {
            to: Role::Reviewer,
            from_role: Role::Author,
            ..point
        };
        assert_eq!(told_on(&issue, &to_reviewer), marked(told(&to_reviewer)));
    }

    fn an_author_fixing_ci_on_a_commit_pushed_in_review_pushes_again_and_runs_no_ready() {
        let mut issue = lamp_in_review("deadbeef");
        issue.checks_ok = Some(false);
        issue.fix = vec!["CI check rust failed".into()];
        let repos = [ProjectId::new("watch")];
        let text = fixes(&issue, &repos, &issue.fix);
        for said in [
            "CI failed on the commit pushed to watch#31 during its review. Fix these now, in \
             this review:\n",
            "- CI check rust failed",
            "Then commit and push to the pull request, and tell the reviewer what changed: \
             temet-work tell watch#31 reviewer -",
            "Do not run temet-work ready: watch#31 is already in review",
        ] {
            assert!(text.contains(said), "{said:?} in:\n{text}");
        }
        assert!(!text.contains("run: temet-work ready"), "{text}");
        let task = write(
            Role::Author,
            &issue,
            Some("ankh-morpork/watch"),
            &[],
            Workplace::default(),
            &[],
            &[],
        )
        .task;
        assert!(
            task.contains("CI failed on the commit pushed to it during the review")
                && task.contains("Do not run temet-work ready: watch#31 is already in review")
                && !task.contains("run: temet-work ready"),
            "{task}"
        );
        issue.stage = Stage::Fixing { round: 1 };
        let text = fixes(&issue, &repos, &issue.fix);
        assert!(
            text.contains("Then push and run: temet-work ready watch#31"),
            "{text}"
        );
    }

    fn a_reviewer_told_of_a_commit_pushed_in_review_judges_what_changed_since_its_head() {
        let mut issue = lamp_in_review("feedface0123456789abcdef");
        issue
            .revised_from
            .insert(ProjectId::new("watch"), "c0ffee0123456789abcdef".into());
        let text = review_hearing(&issue, 1, &[], &[], &[], &ReadersFolder::Empty);
        assert!(
            text.starts_with(
                "temet-work: The author pushed feedface0123 during this review: judge what \
                 changed since c0ffee012345, then give your verdict. watch#31 is still in \
                 review round 1.\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("temet-work review watch#31 approve"),
            "{text}"
        );
        assert!(!text.contains("this is review round"), "{text}");
        let running = "The checks may still be running: read the change against the plan and its \
            done-when lines now and do not wait for them. The merge waits for them, and \
            temet-work ci watch#31 shows their state.\n";
        for heard in [
            &text,
            &next_round(&issue, 1, &[], &[]),
            &lamp_task(Role::Reviewer, &issue),
        ] {
            assert_eq!(heard.matches(running).count(), 1, "{heard}");
            assert!(!heard.contains("checks passed"), "{heard}");
        }
        issue.revised_from.clear();
        assert_eq!(
            review_hearing(&issue, 1, &[], &[], &[], &ReadersFolder::Empty),
            next_round_hearing(&issue, 1, &[], &[], &[], &ReadersFolder::Empty)
        );
    }

    fn a_reminder_names_the_step_command_and_how_to_reach_the_issues_agents() {
        let id = lamp_issue().id;
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let text = nudge(role, &id);
            assert!(
                text.starts_with("temet-work: watch#31 is still waiting on you"),
                "{text}"
            );
            assert!(
                text.contains("First answer any message another agent of this issue sent you. ")
                    && text.contains("temet-work ask watch#31 ROLE -")
                    && text.ends_with("For a message, use temet-work tell watch#31 ROLE -."),
                "{text}"
            );
            assert_eq!(
                text.contains("temet-work arbitrate watch#31 -"),
                role != Role::Arbiter,
                "{text}"
            );
        }
        let mut issue = lamp_issue();
        issue.stage = Stage::Working;
        issue.questions.push(crate::model::Question {
            n: 2,
            from: AgentId::new("author-4"),
            from_role: Role::Author,
            text: "May schema/ join my folders?".into(),
            options: vec!["widen to schema/".into()],
            stall: false,
            moved: 0,
            ruled: None,
        });
        let brief = lamp_task(Role::Arbiter, &issue);
        for line in [
            "Question 2 from the author author-4, which asked:\nMay schema/ join my folders?\n  option 1: widen to schema/",
            "temet-work rule watch#31 --question N - <<'RULING'",
        ] {
            assert!(brief.contains(line), "{line} is not in {brief}");
        }
        assert!(!brief.contains("is disputed"), "{brief}");
        issue.questions[0].ruled = Some(crate::ids::DecisionId(9));
        assert!(!lamp_task(Role::Arbiter, &issue).contains("Question 2"));
    }

    fn a_refiner_is_told_the_projects_plan_stage_text() {
        let brief = ruled_task(Role::Refiner, &lamp_issue());
        assert!(
            brief.contains(
                "A lamp with no oil: refuse it, or list it under Problems. It is issue 31 of \
                 ankh-morpork/watch in its tracker."
            ),
            "{brief}"
        );
        assert!(
            brief.contains(&format!(
                "{WATCH_RULES}Split a plan whose change would pass about 800 lines"
            )),
            "{brief}"
        );
        assert!(!lamp_task(Role::Refiner, &lamp_issue()).contains(WATCH_RULES));
    }

    /// The sentences of `text` that tell its reader to read something.
    fn reading(text: &str) -> Vec<&str> {
        text.split('\n')
            .flat_map(|line| line.split_inclusive(". "))
            .map(str::trim)
            .filter(|s| {
                s.split(|c: char| !c.is_alphabetic())
                    .any(|word| word.eq_ignore_ascii_case("read"))
            })
            .collect()
    }

    fn a_refiner_reads_the_default_branch_not_the_files_in_its_folder() {
        let code = "Read the code it touches at the head of the repository's default branch with \
                    temet-work show and temet-work search, not as the files in this folder stand.";
        let each = " Do this for each of the area's repositories the change may touch, naming it \
                    as PROJECT.";
        let area = [ProjectId::new("ui"), ProjectId::new("docs")];
        for repos in [&area[..0], &area[..]] {
            for shared in [false, true] {
                let place = Workplace {
                    shared,
                    ..Workplace::default()
                };
                let task = write(Role::Refiner, &lamp_issue(), None, repos, place, &[], &[]).task;
                let project = format!(" PROJECT is {}.", lamp_issue().id.project);
                let each = if repos.is_empty() {
                    project.as_str()
                } else {
                    each
                };
                let told = format!("Read the issue. {code}{each} Change no file here.\n");
                assert!(task.contains(&told), "shared {shared}:\n{task}");
                let task_without_notes = without_how_to_note(task.clone(), Role::Refiner);
                let mut rest = reading(&task_without_notes);
                rest.retain(|s| !told.contains(s) && !LEAVE_THE_FOLDER.contains(s));
                assert_eq!(rest, Vec::<&str>::new(), "{task}");
                assert!(!task.contains("touches in this folder"), "{task}");
            }
        }
    }

    fn a_reader_in_a_checkout_its_projects_readers_share_reads_the_files_there() {
        let here = ReadersFolder::Checkout(lamp_issue().id.project.clone());
        let place = |reads: &ReadersFolder| Workplace {
            reads: reads.clone(),
            ..Workplace::default()
        };
        let code = format!(
            "Read the issue. Read the code it touches in this folder, which holds a recent head of \
             {}'s default branch.",
            lamp_issue().id.project
        );
        let each = " Read the area's other repositories it may touch with temet-work show and \
                    temet-work search, naming each as PROJECT.";
        let area = [ProjectId::new("ui"), ProjectId::new("docs")];
        for repos in [&area[..0], &area[..]] {
            let task = write(
                Role::Refiner,
                &lamp_issue(),
                None,
                repos,
                place(&here),
                &[],
                &[],
            )
            .task;
            let each = if repos.is_empty() { "" } else { each };
            assert!(
                task.contains(&format!("{code}{each} Change no file here.\n")),
                "{task}"
            );
            assert!(
                !task.contains("not as the files in this folder stand"),
                "{task}"
            );
        }
        let next =
            |reads: &ReadersFolder| next_round_hearing(&lamp_issue(), 2, &[], &[], &[], reads);
        for (reads, told, not) in [
            (&here, LEAVE_THE_CHECKOUT, LEAVE_THE_FOLDER),
            (&ReadersFolder::Empty, LEAVE_THE_FOLDER, LEAVE_THE_CHECKOUT),
        ] {
            for role in [Role::Refiner, Role::Reviewer, Role::Arbiter] {
                let task = write(role, &lamp_issue(), None, &[], place(reads), &[], &[]).task;
                assert!(task.contains(told), "{role:?}: {task}");
                assert!(!task.contains(not), "{role:?}: {task}");
            }
            assert!(next(reads).contains(told));
            assert!(!next(reads).contains(not));
        }
        assert!(
            LEAVE_THE_CHECKOUT.starts_with(
                "This folder is a checkout of a recent head of the project's default branch, \
                 shared with the project's other readers."
            ) && LEAVE_THE_CHECKOUT.contains("Build nothing and run no tests")
                && LEAVE_THE_CHECKOUT.contains("at the latest head of the default branch")
                && !LEAVE_THE_CHECKOUT.contains("git fetch")
        );
        let world = investigating();
        let looking = Investigating {
            formats: Vec::new(),
            group: &world.groups[&GroupId::new("watch")],
            covered: Vec::new(),
            closed: Vec::new(),
            notes: Vec::new(),
            milestone: None,
        };
        let ankh = ReadersFolder::Checkout(ProjectId::new("ankh"));
        for shared in [false, true] {
            let task = investigate(
                &looking,
                Workplace {
                    shared,
                    ..place(&ankh)
                },
                &[],
            )
            .task;
            assert!(task.contains(&investigator_reads_here(&ProjectId::new("ankh"))));
            assert!(
                task.contains(
                    "This folder is a checkout of a recent head of ankh's default branch"
                ),
                "{task}"
            );
            assert!(!task.contains(INVESTIGATOR_READS), "{task}");
            assert!(!task.contains("Another issue's author"), "{task}");
        }
        let task = investigate(&looking, place(&ReadersFolder::Empty), &[]).task;
        assert!(task.contains(INVESTIGATOR_READS), "{task}");
    }

    #[test]
    fn an_investigator_reads_through_temet_work_its_projects_and_milestone_and_no_merged_pull_requests()
     {
        an_investigator_reads_through_temet_work_not_a_checkout();
        the_investigator_brief_names_projects_and_milestone();
        an_investigator_reads_no_merged_pull_requests_for_defects();
    }

    fn an_investigator_reads_through_temet_work_not_a_checkout() {
        let docs_and_code = "Read each repository's docs and code at the head of its default \
                             branch with temet-work show and temet-work search, not as the files \
                             in a checkout stand: temet-work show PROJECT PATH prints a file, or a \
                             folder's entries, and temet-work search PROJECT PATTERN prints each \
                             line that matches PATTERN (a regular expression, as grep -E takes it) \
                             as path:line:text. There PROJECT is a project above or one of an \
                             area's repositories. Make no checkout or clone of any repository, \
                             build nothing and run no tests.";
        for held in [false, true] {
            let mut world = investigating();
            world.apply(&crate::flow::tests::format_file(
                "ankh",
                "issue_sections=['Why','Check']",
            ));
            world.apply(&Event::FolderAdded {
                folder: FolderId::new("f2"),
                project: ProjectId::new("ui"),
                machine: MachineId::new("morpork"),
                path: "/srv/ui/1".into(),
                kind: Default::default(),
            });
            if held {
                let issue = IssueId::new("ankh", "1");
                world.apply(&Event::IssueSynced {
                    labels: None,
                    issue: issue.clone(),
                    title: "Mend the clock".into(),
                    milestone: Some(MilestoneId::new("First")),
                    depends_on: vec![],
                    order: 1,
                    from_outside: false,
                    closed: false,
                });
                world.apply(&Event::PlanWritten {
                    issue,
                    plan: Plan::default(),
                });
            }
            let folder = &world.folders[&FolderId::new("f1")];
            assert_eq!(folder.holder.is_some(), held);
            world.readers = Some(PathBuf::from("/var/lib/temet-work/readers"));
            let launch = world
                .launch_investigator(&GroupId::new("watch"))
                .expect("launch");
            assert_eq!(
                launch.brief.folder,
                Some(PathBuf::from("/var/lib/temet-work/readers/ankh"))
            );
            let task = launch.brief.task;
            for line in [
                "For ankh, include these headings in the issue body: ## Why, ## Check.",
                "- ankh: city/ankh in its tracker\n",
                "- guild: GLD in its tracker, for the area's repositories ui\n",
            ] {
                assert!(
                    task.contains(line),
                    "held {held}: missing {line:?} in:\n{task}"
                );
            }
            for gone in [
                "/srv/",
                "checkout to fetch in",
                "separate checkout",
                "git show",
                "fetch,",
            ] {
                assert!(!task.contains(gone), "held {held}: {gone:?} in:\n{task}");
            }
            assert!(
                task.contains(&format!(
                    "{docs_and_code}\nRead, in this order:\n1. Each project's docs at that head, "
                )),
                "held {held}:\n{task}"
            );
            let mut rest = reading(&task);
            rest.retain(|s| !docs_and_code.contains(s));
            assert_eq!(rest, ["Read, in this order:"], "held {held}:\n{task}");
        }
    }

    /// A world where the group watch, over ankh and the area guild (whose tracker
    /// holds its repositories' issues), investigates.
    fn investigating() -> World {
        let mut events = vec![
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            },
            Event::ProjectAdded {
                project: ProjectId::new("ui"),
                tracker: String::new(),
                name: String::new(),
                code_host: Some("fake".into()),
                repo: Some("guild/ui".into()),
            },
            Event::AreaDefined {
                area: ProjectId::new("guild"),
                name: "Thieves' Guild".into(),
                projects: vec![ProjectId::new("ui")],
                tracker: "fake".into(),
                tracker_name: "GLD".into(),
            },
            Event::FolderAdded {
                folder: FolderId::new("f1"),
                project: ProjectId::new("ankh"),
                machine: MachineId::new("morpork"),
                path: "/srv/ankh/1".into(),
                kind: Default::default(),
            },
            Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("ankh")],
                areas: vec![ProjectId::new("guild")],
                milestones: vec![MilestoneId::new("First"), MilestoneId::new("Second")],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
        ];
        events.push(Event::InvestigationStarted {
            group: GroupId::new("watch"),
            agent: AgentId::new("investigator-1"),
            at_ms: 1_795_784_700_000,
        });
        World::replay(&events).0
    }

    fn task(w: &World) -> String {
        w.launch_investigator(&GroupId::new("watch"))
            .expect("launch")
            .brief
            .task
    }

    fn the_investigator_brief_names_projects_and_milestone() {
        let t = task(&investigating());
        for line in [
            "Investigate for group Night watch (watch): its work queue is short.",
            "It takes issues from:\n\
             - ankh: city/ankh in its tracker\n\
             - guild: GLD in its tracker, for the area's repositories ui\n",
            "Each issue you file goes in milestone Second, the last the group takes; to file one \
             in another the group takes, add --milestone M. The group takes, first to last: First, \
             Second.",
            "1. Each project's docs at that head, for work they plan that is not built yet.",
            "2. The open issues of each project, so you know what is covered already.",
            "Then file one issue for each planned item no open issue covers:\ntemet-work file \
             PROJECT \"<title>\" - <<'BODY'\n",
            "file the waiting one with --depends-on and the id the reply named",
            "Never file an issue an open one already covers. Change no file.",
        ] {
            assert!(t.contains(line), "missing {line:?} in:\n{t}");
        }
        assert!(
            before_stop(&t).ends_with(
                "When you have filed every issue you found, run: temet-work investigated watch"
            ),
            "{t}"
        );
        let defects = "File no issue for a defect in merged work: review fixes what it finds in \
                       the pull request itself.";
        assert!(!t.contains(defects), "{t}");
        let mut w = investigating();
        w.apply(&Event::ProjectFileRead {
            project: ProjectId::new("ankh"),
            commit: "5eed1e55b0a710".into(),
            text: Some("[briefs]\ninvestigator = \".temet-work/briefs/investigator.md\"\n".into()),
            briefs: [(
                ".temet-work/briefs/investigator.md".to_string(),
                format!("{defects}\n"),
            )]
            .into(),
        });
        let t = task(&w);
        assert!(
            t.contains(&format!("ankh's own instructions:\n{defects}\n\n")),
            "{t}"
        );
        assert!(
            before_stop(&t).ends_with(
                "When you have filed every issue you found, run: temet-work investigated watch"
            ),
            "{t}"
        );
    }

    fn an_investigator_reads_no_merged_pull_requests_for_defects() {
        let t = task(&investigating());
        assert!(!t.contains("3. "), "{t}");
        assert!(!t.contains("pull requests merged"), "{t}");
        assert!(!t.contains("one for each defect"), "{t}");
    }

    /// What `temet-work status` names on the line counting the rules a brief
    /// leaves out.
    const RULES_LEFT_OUT: &str = "earlier rules are left out here; temet-work status lists every \
                                  kept rule whole, under Rules.\n";

    #[test]
    fn no_brief_is_over_the_limit_and_long_parts_keep_their_numbers_and_the_plans_checks() {
        no_brief_is_over_the_limit_whatever_the_size_of_its_parts();
        a_block_of_80_long_points_keeps_all_80_numbers_in_four_texts_under_the_limit();
        ten_rounds_forty_checks_and_forty_rules_keep_three_briefs_under_128_kib();
        a_projects_rules_near_the_limit_are_cut_and_the_plans_checks_stay_whole();
        every_text_temet_work_types_or_passes_as_a_task_starts_with_the_marker();
    }

    fn every_text_temet_work_types_or_passes_as_a_task_starts_with_the_marker() {
        let issue = lamp_issue();
        let id = issue.id.clone();
        let from = crate::ids::AgentId::new("reviewer-1");
        let message = |to, text: &str| crate::model::Message {
            n: 1,
            issue: id.clone(),
            from: from.clone(),
            from_role: Role::Reviewer,
            to,
            text: text.into(),
            at: 0,
            heard_by: None,
            change: None,
            not_heard: None,
            peer: None,
        };
        let mut in_review = issue.clone();
        in_review.stage = Stage::InReview { round: 1 };
        let point = message(Role::Author, "The rota skips Sam Vimes");
        let mut texts = vec![
            moved(
                "A person moved you.",
                Role::Reviewer,
                &issue,
                None,
                &[],
                &ReadersFolder::Empty,
                &[],
                &Rules {
                    own: &[],
                    kept: &[],
                    heard: &[],
                },
            ),
            investigation_nudge(&GroupId::new("watch")),
            called(Role::Author, &in_review, &[&point]),
            called(Role::Reviewer, &issue, &[&point]),
            told_on(&in_review, &point),
            told_on(&issue, &message(Role::Reviewer, "done")),
            task(&investigating()),
            fixes(&issue, &[ProjectId::new("watch")], &["light it".into()]),
            next_round(&in_review, 2, &[], &[]),
            review_hearing(&in_review, 2, &[], &[], &[], &ReadersFolder::Empty),
        ];
        let mut revised = lamp_in_review("feedface0123456789abcdef");
        revised
            .revised_from
            .insert(ProjectId::new("watch"), "c0ffee0123456789abcdef".into());
        texts.push(review_hearing(
            &revised,
            1,
            &[],
            &[],
            &[],
            &ReadersFolder::Empty,
        ));
        let mut fixing = issue.clone();
        fixing.stage = Stage::Fixing { round: 1 };
        fixing.reviews = vec![block_of(1, vec!["light it".into()])];
        texts.push(fixes(
            &fixing,
            &[ProjectId::new("watch")],
            &["light it".into()],
        ));
        let from_agent = crate::ids::AgentId::new("author-1");
        for role in [
            Role::Refiner,
            Role::Author,
            Role::Reviewer,
            Role::Arbiter,
            Role::Investigator,
            Role::Analyst,
        ] {
            texts.push(write(role, &issue, None, &[], Workplace::default(), &[], &[]).task);
            texts.push(nudge(role, &id));
            texts.push(nudge_before_stop(role, &id, true));
            texts.push(nudge_before_stop(role, &id, false));
            texts.push(resume_message(role, &id, &from_agent));
            texts.push(resume_after_end(role, &id, &from_agent));
        }
        for text in texts {
            assert!(text.starts_with("temet-work: "), "{text}");
            assert_eq!(text.matches(MARKER).count(), 1, "{text}");
            assert!(text.len() <= fit::LIMIT, "{} bytes", text.len());
        }
    }

    fn no_brief_is_over_the_limit_whatever_the_size_of_its_parts() {
        let long = |what: &str| -> Vec<String> {
            (1..=200)
                .map(|i| format!("{what} {i}: {}", "x".repeat(fit::ITEM_CHARS)))
                .collect()
        };
        let rules = long("rule");
        let points = long("point");
        let mut answered = block_of(1, points.clone());
        answered.replies = long("reply");
        let pulls: Vec<Pulled> = (1..=20)
            .map(|n| Pulled {
                branch: Some(format!("watch-31-lamp-{n}")),
                ..pulled(&format!("watch-{n}"), &n.to_string(), None)
            })
            .collect();
        let held: Vec<Held> = pulls
            .iter()
            .map(|p| Held {
                project: p.project.clone(),
                repo: p.repo.clone(),
                path: format!("/srv/{}", p.project),
            })
            .collect();
        let mut issue = lamp_issue();
        issue.plan = Some(plan_of(long("check")));
        let brief = |role, issue: &Issue| {
            let place = Workplace {
                held: held.clone(),
                ..Workplace::default()
            };
            write(role, issue, None, &[], place, &pulls, &rules).task
        };
        let mut new = issue.clone();
        new.plan = None;
        let refiner = brief(Role::Refiner, &new);
        let mut fixing = issue.clone();
        fixing.stage = Stage::Fixing { round: 1 };
        fixing.reviews = vec![block_of(1, points.clone())];
        fixing.fix.clone_from(&points);
        let author = brief(Role::Author, &fixing);
        let mut reviewed = issue.clone();
        reviewed.stage = Stage::InReview { round: 2 };
        reviewed.reviews = vec![answered.clone()];
        let reviewer = brief(Role::Reviewer, &reviewed);
        issue.stage = Stage::Arbitration { round: 2 };
        issue.reviews = vec![answered, block_of(2, points)];
        let arbiter = brief(Role::Arbiter, &issue);
        let world = investigating();
        let looking = Investigating {
            formats: Vec::new(),
            group: &world.groups[&GroupId::new("watch")],
            covered: Vec::new(),
            closed: Vec::new(),
            notes: Vec::new(),
            milestone: None,
        };
        let investigator = investigate(&looking, Workplace::default(), &rules).task;

        for (role, text, command) in [
            (
                "refiner",
                &refiner,
                "\ntemet-work plan watch#31 - <<'PLAN'\n".to_string(),
            ),
            (
                "author",
                &author,
                format!("run: temet-work ready watch#31 {}", reply_flags(200)),
            ),
            (
                "reviewer",
                &reviewer,
                how_to_judge(&reviewed, 2, "<what to fix>", false),
            ),
            (
                "arbiter",
                &arbiter,
                "Then run, with one line per disputed point, in its order: temet-work rule \
                 watch#31 \"1 upheld: <why>\" \"2 rejected: <why>\" ..."
                    .into(),
            ),
            (
                "investigator",
                &investigator,
                "run: temet-work investigated watch".into(),
            ),
        ] {
            assert!(text.len() <= fit::LIMIT, "{role}: {} bytes", text.len());
            assert!(text.contains(&command), "{role}: no {command:.80}");
            assert!(text.contains(RULES_LEFT_OUT), "{role}");
        }
        for text in [&refiner, &investigator] {
            assert!(text.contains(&rules[199][..40]));
            assert!(!text.contains(&rules[100][..40]));
        }
        for (role, text) in [
            ("author", &author),
            ("reviewer", &reviewer),
            ("arbiter", &arbiter),
        ] {
            assert!(
                text.contains("left out here; temet-work issue watch#31 lists every"),
                "{role}"
            );
        }

        for count in [3_000, 4_500] {
            let short: Vec<String> = (1..=count).map(|n| format!("p{n}")).collect();
            let mut issue = lamp_issue();
            issue.plan = Some(plan_of(vec!["a dry lamp is refused".into()]));
            issue.stage = Stage::Fixing { round: 1 };
            issue.reviews = vec![block_of(1, short.clone())];
            issue.fix.clone_from(&short);
            let form = format!(
                "--reply \"<reply to point 1>\" ... --reply \"<reply to point {count}>\" (one \
                 --reply for each of the {count} points, in their order)"
            );
            let author = lamp_task(Role::Author, &issue);
            let fixed = fixes(&issue, &[ProjectId::new("watch")], &short);
            for (name, text) in [("author", &author), ("fixes", &fixed)] {
                assert!(
                    text.len() <= fit::LIMIT,
                    "{count} {name}: {} bytes",
                    text.len()
                );
                assert!(text.contains(&form), "{count} {name}");
            }
        }
        assert_eq!(
            reply_flags(MOST_POINTS).matches("--reply").count(),
            MOST_POINTS
        );
    }

    fn an_item_over_a_thousand_characters_is_cut_between_characters_with_its_pointer() {
        let long = |what: &str| {
            let mut text = format!("{what}: ");
            while text.len() < 2048 {
                text.push_str("Ankh-Morpork ✓");
            }
            text
        };
        let first = |text: &str| -> String { text.chars().take(fit::ITEM_CHARS).collect() };
        let cut = |text: &str| format!("{}{}", first(text), pointer(31));
        let (point, reply, fix, rule) = (long("point"), long("reply"), long("fix"), long("rule"));
        let check = format!("{} (shown by: the lamp test)", long("check"));
        let exact_done = "✓".repeat(fit::ITEM_CHARS - " (shown by: the lamp test)".len());
        let exact = format!("{exact_done} (shown by: the lamp test)");
        assert_eq!(exact.chars().count(), fit::ITEM_CHARS);
        let rules = vec![rule.clone()];
        let ruled = format!("- {}{RULE_POINTER}\n", first(&rule));

        let id = IssueId::new("watch", "31");
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: id.clone(),
            title: "Light the lamps".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let mut issue = world.issues[&id].clone();
        issue.plan = Some(Plan {
            checks: vec![
                Check::new(long("check"), "the lamp test"),
                Check::new(exact_done, "the lamp test"),
            ],
            ..Plan::default()
        });
        let mut answered = block_of(1, vec![point.clone()]);
        answered.replies = vec![reply.clone()];
        let brief = |role, issue: &Issue| {
            write(role, issue, None, &[], Workplace::default(), &[], &rules).task
        };

        issue.stage = Stage::Fixing { round: 2 };
        issue.reviews = vec![answered.clone(), block_of(2, vec![point.clone()])];
        issue.fix = vec![fix.clone()];
        let author = brief(Role::Author, &issue);
        let fixed = fixes(&issue, &[ProjectId::new("watch")], &issue.fix);
        for (text, held) in [
            (
                &author,
                vec![
                    format!("- {}\n", cut(&fix)),
                    format!("1. {}\n", cut(&point)),
                    format!("- {}\n", cut(&check)),
                    format!("- {exact}\n"),
                    ruled.clone(),
                ],
            ),
            (
                &fixed,
                vec![
                    format!("- {}\n", cut(&fix)),
                    format!("1. {}\n", cut(&point)),
                ],
            ),
        ] {
            for item in held {
                assert!(text.contains(&item), "no {item:.60} in:\n{text:.300}");
            }
        }

        issue.reviews = vec![answered];
        issue.stage = Stage::InReview { round: 2 };
        let judged = [
            format!("1. {}\n", cut(&check)),
            format!("2. {exact}\n"),
            format!(
                "1. {}\n   The author's reply: {}\n",
                cut(&point),
                cut(&reply)
            ),
        ];
        let reviewer = brief(Role::Reviewer, &issue);
        let again = next_round(&issue, 2, &[], &[]);
        for text in [&reviewer, &again] {
            for item in &judged {
                assert!(text.contains(item), "no {item:.60} in:\n{text:.300}");
            }
        }
        assert!(reviewer.contains(&ruled), "{reviewer}");
        issue.stage = Stage::Arbitration { round: 1 };
        let arbiter = brief(Role::Arbiter, &issue);
        for item in [
            format!("- {}\n", cut(&check)),
            format!("- {exact}\n"),
            format!(
                "    1. {}\n       The author's reply: {}\n",
                cut(&point),
                cut(&reply)
            ),
            ruled.clone(),
        ] {
            assert!(arbiter.contains(&item), "no {item:.60} in:\n{arbiter:.300}");
        }
        let looking = investigating();
        let what = Investigating {
            formats: Vec::new(),
            group: &looking.groups[&GroupId::new("watch")],
            covered: Vec::new(),
            closed: Vec::new(),
            notes: Vec::new(),
            milestone: None,
        };
        for text in [
            brief(Role::Refiner, &issue),
            investigate(&what, Workplace::default(), &rules).task,
        ] {
            assert!(text.ends_with(&ruled), "{text}");
        }

        issue.fix = vec![fix.clone()];
        world.issues.insert(id.clone(), issue);
        world.rules.insert(
            crate::ids::RuleId(1),
            crate::model::Rule {
                id: crate::ids::RuleId(1),
                text: rule.clone(),
                decision: crate::ids::DecisionId(1),
                issue: id.clone(),
                decided_by: AgentId::new("refiner-1"),
                overturned_by: "person".into(),
                state: crate::model::RuleState::Kept,
                trial: None,
            },
        );
        let view = crate::text::issue(&world, &id, &Err("not read here".into())).expect("known");
        for item in [
            format!("  - {check}\n"),
            format!("  - {fix}\n"),
            format!("    1. {point}\n       The author's reply: {reply}\n"),
        ] {
            assert!(view.contains(&item), "no {item:.60} in:\n{view:.300}");
        }
        assert!(!view.contains("cut here"), "{view}");
        let status = crate::text::text(&world, &std::collections::BTreeMap::new());
        assert!(
            status.contains(&format!(" kept: {rule} (from decision 1")),
            "{status}"
        );
    }

    fn a_block_of_80_long_points_keeps_all_80_numbers_in_four_texts_under_the_limit() {
        let points = two_kb("point", 80);
        let mut issue = lamp_issue();
        issue.plan = Some(plan_of(vec!["a dry lamp is refused".into()]));
        issue.stage = Stage::Fixing { round: 1 };
        issue.reviews = vec![block_of(1, points.clone())];
        issue.fix.clone_from(&points);
        let author = lamp_task(Role::Author, &issue);
        let fixed = fixes(&issue, &[ProjectId::new("watch")], &points);
        issue.stage = Stage::InReview { round: 2 };
        issue.reviews[0].replies = two_kb("reply", 80);
        let reviewer = lamp_task(Role::Reviewer, &issue);
        let again = next_round(&issue, 2, &[], &[]);
        for (name, text) in [
            ("author", &author),
            ("fixes", &fixed),
            ("reviewer", &reviewer),
            ("next round", &again),
        ] {
            assert!(text.len() <= fit::LIMIT, "{name}: {} bytes", text.len());
            assert!(text.contains(&pointer(31)), "{name}");
            for n in 1..=80 {
                let start = format!("{n}. point {n}: ");
                assert!(
                    text.lines().any(|l| l.starts_with(&start)),
                    "{name}: no {start:?}"
                );
            }
        }
        for text in [&author, &reviewer, &again] {
            let line = text
                .lines()
                .find(|l| l.starts_with("80. point 80: "))
                .expect("point 80");
            assert!(line.ends_with(&pointer(31)), "{line}");
            assert!(line.len() < fit::ITEM_CHARS, "{} bytes", line.len());
        }
        assert!(author.contains(&reply_flags(80)), "{author}");
        assert!(fixed.contains(&reply_flags(80)), "{fixed}");
    }

    fn ten_rounds_forty_checks_and_forty_rules_keep_three_briefs_under_128_kib() {
        let id = IssueId::new("watch", "12");
        let rules = two_kb("rule", 40);
        let mut reviews = ten_rounds();
        let mut issue = gate_in_arbitration(reviews.clone()).issues[&id].clone();
        issue.plan = Some(plan_of(two_kb("check", 40)));
        let brief = |role, issue: &Issue| {
            write(role, issue, None, &[], Workplace::default(), &[], &rules).task
        };
        let arbiter = brief(Role::Arbiter, &issue);
        issue.stage = Stage::Fixing { round: 10 };
        issue.fix.clone_from(&reviews[9].points);
        let author = brief(Role::Author, &issue);
        reviews[9].replies = two_kb("reply of round 10", 6);
        issue.reviews = reviews;
        issue.stage = Stage::InReview { round: 11 };
        issue.fix.clear();
        let reviewer = brief(Role::Reviewer, &issue);
        for (role, text) in [
            ("arbiter", &arbiter),
            ("reviewer", &reviewer),
            ("author", &author),
        ] {
            assert!(text.len() < 131_072, "{role}: {} bytes", text.len());
            assert!(text.len() <= fit::LIMIT, "{role}: {} bytes", text.len());
            assert!(text.contains(&pointer(12)), "{role}");
        }
    }

    fn a_line_break_in_a_check_or_a_fix_point_makes_no_numbered_line() {
        let broken = "\n2. dry lamp refused";
        let point = format!("trim the wick{broken}");
        let mut issue = lamp_issue();
        issue.plan = Some(Plan {
            checks: vec![Check::new(
                format!("the lamp is lit{broken}"),
                format!("the lamp test{broken}"),
            )],
            ..Plan::default()
        });
        issue.stage = Stage::Fixing { round: 1 };
        issue.reviews = vec![block_of(1, vec![point.clone()])];
        issue.fix = vec![point];
        let author = lamp_task(Role::Author, &issue);
        let fixed = fixes(&issue, &[ProjectId::new("watch")], &issue.fix);
        issue.reviews[0].replies = vec!["trimmed it".into()];
        issue.stage = Stage::InReview { round: 2 };
        let reviewer = lamp_task(Role::Reviewer, &issue);
        let again = next_round(&issue, 2, &[], &[]);
        issue.stage = Stage::Arbitration { round: 1 };
        let arbiter = lamp_task(Role::Arbiter, &issue);
        for (name, text) in [
            ("reviewer", &reviewer),
            ("next round", &again),
            ("arbiter", &arbiter),
            ("author", &author),
            ("fixes", &fixed),
        ] {
            assert!(
                !text.lines().any(|l| l.starts_with("2.")),
                "{name}:\n{text}"
            );
            assert!(
                text.lines()
                    .any(|l| l.starts_with("  ") && l.trim_start() == "2. dry lamp refused"),
                "{name}:\n{text}"
            );
        }
        for told in [
            "- trim the wick\n  2. dry lamp refused\n",
            "1. trim the wick\n   2. dry lamp refused\n",
            "- the lamp is lit\n  2. dry lamp refused (shown by: the lamp test\n  2. dry lamp \
             refused)\n",
        ] {
            assert!(author.contains(told), "no {told:?} in:\n{author}");
        }
        assert!(
            reviewer.contains(
                "1. the lamp is lit\n   2. dry lamp refused (shown by: the lamp test\n   2. dry \
                 lamp refused)\n"
            ),
            "{reviewer}"
        );
        let rules = ["Which oil? Prefer: whale.\n- Why: it burns clean".to_string()];
        let task = write(
            Role::Refiner,
            &issue,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        assert!(
            task.ends_with("- Which oil? Prefer: whale.\n  - Why: it burns clean\n"),
            "{task}"
        );
    }
    fn every_brief_says_to_stop_when_a_person_says_so_before_the_kept_rules() {
        let issue = lamp_issue();
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let task = lamp_task(role, &issue);
            assert!(task.ends_with(&format!("\n\n{STOP}")), "{role:?}: {task}");
        }
        let rules = ["Which oil? Prefer: whale.".to_string()];
        let task = write(
            Role::Author,
            &issue,
            None,
            &[],
            Workplace::default(),
            &[],
            &rules,
        )
        .task;
        let stop = task.find(STOP).expect("the stop paragraph");
        let kept = task
            .find("Rules from overturned decisions")
            .expect("the kept rules");
        assert!(stop < kept, "{task}");
    }

    /// The lamp issue with a plan of one check and the person's checks
    /// `persons`, at `stage`.
    fn lamp_held_to(base: &Issue, persons: &[(&str, &str)], stage: Stage) -> Issue {
        let mut issue = base.clone();
        issue.plan = Some(plan_of(vec!["a dry lamp is refused".into()]));
        issue.person_checks = persons.iter().map(|(d, p)| Check::new(*d, *p)).collect();
        issue.stage = stage;
        issue
    }

    const PERSONS: [(&str, &str); 2] = [
        ("a lamp is filled before dusk", "the dusk test"),
        ("Sam Vimes signs the oil log", ""),
    ];

    const LISTED: &str = "- a lamp is filled before dusk (shown by: the dusk test)\n\
                          - Sam Vimes signs the oil log\n";

    #[test]
    fn each_role_lists_the_persons_checks_cut_and_counted_as_the_plans_are_and_none_without_them() {
        let issue = lamp_issue();
        a_refiners_brief_lists_the_persons_checks_as_points_its_plan_must_hold(&issue);
        an_authors_brief_lists_the_persons_checks_beside_the_plans(&issue);
        a_reviewers_brief_lists_the_persons_checks(&issue);
        an_arbiters_brief_lists_the_persons_checks(&issue);
        a_brief_for_an_issue_with_no_persons_checks_has_no_such_part(&issue);
        the_persons_checks_too_long_for_the_room_are_cut_and_counted_as_the_plans_are(&issue);
    }

    fn a_refiners_brief_lists_the_persons_checks_as_points_its_plan_must_hold(issue: &Issue) {
        let task = lamp_task(
            Role::Refiner,
            &lamp_held_to(issue, &PERSONS, Stage::Refining),
        );
        assert!(
            task.contains(&format!(
                "The person's checks, each a point your plan must hold:\n{LISTED}"
            )),
            "{task}"
        );
        assert!(
            task.contains(
                "The plan yours replaces had these checks:\n\
                 - a dry lamp is refused (shown by: the gate test)\n"
            ),
            "{task}"
        );
    }

    fn an_authors_brief_lists_the_persons_checks_beside_the_plans(issue: &Issue) {
        let task = lamp_task(Role::Author, &lamp_held_to(issue, &PERSONS, Stage::Working));
        assert!(
            task.contains(&format!(
                "- a dry lamp is refused (shown by: the gate test)\n\
                 The person's checks, each to hold too:\n{LISTED}"
            )),
            "{task}"
        );
    }

    fn a_reviewers_brief_lists_the_persons_checks(issue: &Issue) {
        let task = lamp_task(
            Role::Reviewer,
            &lamp_held_to(issue, &PERSONS, Stage::InReview { round: 1 }),
        );
        assert!(
            task.contains(&format!("The person's checks:\n{LISTED}")),
            "{task}"
        );
    }

    fn an_arbiters_brief_lists_the_persons_checks(issue: &Issue) {
        let task = lamp_task(
            Role::Arbiter,
            &lamp_held_to(issue, &PERSONS, Stage::Arbitration { round: 3 }),
        );
        assert!(
            task.contains(&format!(
                "- a dry lamp is refused (shown by: the gate test)\n\
                 The person's checks:\n{LISTED}"
            )),
            "{task}"
        );
    }

    fn a_brief_for_an_issue_with_no_persons_checks_has_no_such_part(issue: &Issue) {
        for (role, stage) in [
            (Role::Refiner, Stage::Refining),
            (Role::Author, Stage::Working),
            (Role::Reviewer, Stage::InReview { round: 1 }),
            (Role::Arbiter, Stage::Arbitration { round: 3 }),
        ] {
            let task = lamp_task(role, &lamp_held_to(issue, &[], stage));
            assert!(!task.contains("person's check"), "{role:?}: {task}");
        }
    }

    fn the_persons_checks_too_long_for_the_room_are_cut_and_counted_as_the_plans_are(
        issue: &Issue,
    ) {
        let long: Vec<String> = (1..=600)
            .map(|i| format!("person's check {i}: {}", "x".repeat(fit::ITEM_CHARS)))
            .collect();
        let persons: Vec<(&str, &str)> = long.iter().map(|c| (c.as_str(), "")).collect();
        for (role, stage) in [
            (Role::Refiner, Stage::Refining),
            (Role::Author, Stage::Working),
            (Role::Reviewer, Stage::InReview { round: 1 }),
            (Role::Arbiter, Stage::Arbitration { round: 3 }),
        ] {
            let few = lamp_task(role, &lamp_held_to(issue, &persons[..3], stage));
            for check in &long[..3] {
                let cut = format!("- {}{}\n", &check[..fit::ITEM_CHARS], pointer(31));
                assert!(few.contains(&cut), "{role:?}: {few:.3000}");
            }
            let task = lamp_task(role, &lamp_held_to(issue, &persons, stage));
            assert!(task.len() <= fit::LIMIT, "{role:?}: {} bytes", task.len());
            assert!(
                task.contains("- person's check 1: xxx") && task.contains(&pointer(31)),
                "{role:?}"
            );
            assert!(
                task.contains(
                    "more person's checks are left out here; temet-work issue watch#31 lists \
                     every one whole.\n"
                ),
                "{role:?}"
            );
            assert!(task.ends_with(&format!("\n\n{STOP}")), "{role:?}");
        }
    }

    fn a_projects_rules_near_the_limit_are_cut_and_the_plans_checks_stay_whole() {
        let mut issue = lamp_issue();
        let checks: Vec<String> = (1..=40)
            .map(|n| format!("check {n}: the clock at the Mended Drum strikes {n} times"))
            .collect();
        issue.plan = Some(crate::model::Plan {
            checks: checks
                .iter()
                .map(|c| crate::model::Check::new(c.as_str(), "the bell test"))
                .collect(),
            ..crate::model::Plan::default()
        });
        let rules = "Ring the bell before the hour. ".repeat(4_000);
        assert!(
            rules.len() > fit::LIMIT,
            "the project's text alone is over the limit"
        );
        for role in [Role::Author, Role::Reviewer] {
            let brief = write(
                role,
                &issue,
                None,
                &[],
                Workplace {
                    notes: vec![(ProjectId::new("ankh"), rules.clone())],
                    ..Workplace::default()
                },
                &[],
                &[],
            )
            .task;
            assert!(brief.len() <= fit::LIMIT, "{role:?}: {}", brief.len());
            for c in &checks {
                assert!(brief.contains(c.as_str()), "{role:?} keeps {c}");
            }
            assert!(
                brief.contains("ankh's own instructions:")
                    && brief.contains("[The rest of ankh's instructions is left out"),
                "{role:?}"
            );
        }
    }
}
