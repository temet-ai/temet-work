//! GroupList: agent groups, each group's name and milestones over one [`AgentRow`] per agent, in
//! its dense form: one line of columns, as wide as the list. A group with no agents says so.

use std::rc::Rc;

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::labels::heading::Heading;
use crate::components::labels::stage_tag::Stage;
use crate::components::labels::status_tag::Status;
use crate::components::lists::list_row::ListRow;
use crate::components::lists::row_group_head::RowGroupHead;
use crate::components::nav::agent_row::{AgentRow, ContextFill, Minute, SharedFolder, Used};
use crate::theme::space;

/// An agent in a group, with what its row shows. A field left empty draws an empty cell.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupListAgent {
    pub id: SharedString,
    /// The agent's name, such as author-2: its role and number.
    pub name: SharedString,
    /// The issue it is on, such as watch#3.
    pub on: Option<SharedString>,
    /// The machine it runs on, in a list across machines; none leaves the column out.
    pub machine: Option<SharedString>,
    pub model: Option<SharedString>,
    pub status: Status,
    /// It has ended: its mark says so, whatever its status.
    pub ended: bool,
    /// How long it has been in its state, such as "14m".
    pub since: Option<SharedString>,
    /// Since when it has been in its state, as the clock shows it, such as "14:02".
    pub since_at: Option<SharedString>,
    /// The stage of the issue it is on, whose colour its mark takes while it works.
    pub stage: Option<Stage>,
    /// Its own line on what it is doing.
    pub activity: Option<SharedString>,
    pub context: Option<ContextFill>,
    pub usage: Option<Used>,
    /// Its state in each of the last 30 minutes, oldest first.
    pub series: Vec<Option<Minute>>,
    /// The folder it shares with other live agents.
    pub shared: Option<SharedFolder>,
    /// A person stopped it.
    pub stopped: bool,
}

impl GroupListAgent {
    /// An agent named by its id, in `status`, with nothing else to say.
    pub fn new(id: impl Into<SharedString>, status: Status) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            on: None,
            machine: None,
            model: None,
            status,
            ended: false,
            since: None,
            since_at: None,
            stage: None,
            activity: None,
            context: None,
            usage: None,
            series: Vec::new(),
            shared: None,
            stopped: false,
        }
    }
}

/// A group and its agents, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupListGroup {
    pub id: SharedString,
    pub name: SharedString,
    /// Muted text at the right of the name, such as the milestone the group works on.
    pub note: Option<SharedString>,
    pub agents: Vec<GroupListAgent>,
    /// The muted line in place of the agent rows when there are none, such as "No agents
    /// running · 324 ended"; "No agents" when left out.
    pub empty: Option<SharedString>,
    /// A muted line after the agents, such as "12 more ended".
    pub more: Option<SharedString>,
}

/// What an agent row carries while it is dragged onto an IssueCard: the agent's id.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentDrag {
    pub id: SharedString,
}

type OnSelect = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct GroupList {
    title: SharedString,
    groups: Vec<GroupListGroup>,
    draggable_agents: bool,
    on_select_agent: Option<OnSelect>,
}

impl GroupList {
    pub fn new(groups: Vec<GroupListGroup>) -> Self {
        Self {
            title: "Groups".into(),
            groups,
            draggable_agents: false,
            on_select_agent: None,
        }
    }

    /// The heading over all the groups; "Groups" when left out.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }

    /// Lets each agent row be dragged onto an IssueCard to assign the agent; the drag carries
    /// an [`AgentDrag`] with its id.
    pub fn draggable_agents(mut self, draggable: bool) -> Self {
        self.draggable_agents = draggable;
        self
    }

    /// Called with an agent's id when its row is clicked.
    pub fn on_select_agent(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_agent = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for GroupList {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let draggable = self.draggable_agents;
        let on_select = self.on_select_agent;
        let groups = self.groups.into_iter().enumerate().map(|(i, group)| {
            let head = RowGroupHead::new(group.name).note(group.note);
            let none = group.empty.unwrap_or_else(|| "No agents".into());
            let muted = |line: SharedString| {
                ListRow::new("")
                    .compact(true)
                    .meta(line)
                    .wraps(true)
                    .untitled(true)
            };
            let empty = group.agents.is_empty().then(|| muted(none));
            let more = group.more.map(muted);
            let on_select = on_select.clone();
            let agents = group.agents.into_iter().map(move |agent| {
                let mut row = AgentRow::dense(agent.id.clone(), agent.name, agent.status)
                    .on(agent.on)
                    .ended(agent.ended)
                    .machine(agent.machine)
                    .model(agent.model)
                    .since(agent.since)
                    .since_at(agent.since_at)
                    .stage(agent.stage)
                    .activity(agent.activity)
                    .context(agent.context)
                    .usage(agent.usage)
                    .series(agent.series)
                    .shared(agent.shared)
                    .stopped(agent.stopped);
                if let Some(handler) = on_select.clone() {
                    let id = agent.id.clone();
                    row = row.on_click(move |window, cx| handler(&id, window, cx));
                }
                if draggable {
                    row = row.drag(AgentDrag { id: agent.id });
                }
                row
            });
            let block = div()
                .child(head)
                .children(empty)
                .children(agents)
                .children(more);
            if i > 0 {
                block.mt(space::s5(cx))
            } else {
                block
            }
        });
        div()
            .child(Heading::new(self.title).in_list(true))
            .children(groups)
    }
}
