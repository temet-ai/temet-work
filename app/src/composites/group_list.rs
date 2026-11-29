//! GroupList (`temet-grouplist`): agent groups in a side column, each group's name and
//! milestone over one row per agent with its role, where it runs and its status. A group with
//! no agents says so.

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::heading::Heading;
use crate::components::list_row::ListRow;
use crate::components::status_tag::{Status, StatusTag};
use crate::components::tag::Tag;
use crate::components::{Class, classed};
use crate::theme::space;

/// An agent in a group.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupListAgent {
    pub id: SharedString,
    /// The agent's role in its group, such as author or reviewer.
    pub role: SharedString,
    /// Where it runs or what it is on, such as "clacks#219" or "free". It stays on the role's
    /// line and is cut with an ellipsis when it does not fit; hover shows `detail`.
    pub r#where: Option<SharedString>,
    /// The full text shown on hover over `where`; `where` when left out.
    pub detail: Option<SharedString>,
    pub status: Status,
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
}

/// What an agent row carries while it is dragged onto an IssueCard: the agent's id.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentDrag {
    pub id: SharedString,
}

#[derive(IntoElement)]
pub struct GroupList {
    title: SharedString,
    groups: Vec<GroupListGroup>,
    draggable_agents: bool,
}

/// An agent row as it follows the pointer while dragged: the agent's role as a tag.
struct DraggedAgent {
    role: SharedString,
}

impl Render for DraggedAgent {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Tag::new(self.role.clone())
    }
}

impl GroupList {
    pub fn new(groups: Vec<GroupListGroup>) -> Self {
        Self {
            title: "Groups".into(),
            groups,
            draggable_agents: false,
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
}

impl RenderOnce for GroupList {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let groups = self.groups.into_iter().enumerate().map(|(i, group)| {
            let head = classed(Class::GroupsHead, cx)
                .child(classed(Class::GroupsName, cx).child(group.name))
                .children(
                    group
                        .note
                        .map(|note| classed(Class::GroupsNote, cx).child(note)),
                );
            let none = group.empty.unwrap_or_else(|| "No agents".into());
            let empty = group.agents.is_empty().then(|| {
                ListRow::new("")
                    .compact(true)
                    .meta(none)
                    .class_name(Class::GroupsGroup)
                    .class_name(Class::GroupsEmpty)
            });
            let draggable = self.draggable_agents;
            let agents = group.agents.into_iter().map(move |agent| {
                let id = SharedString::from(format!("agent-{}", agent.id));
                let role = agent.role.clone();
                let row = ListRow::new(agent.role)
                    .compact(true)
                    .strong(true)
                    .class_name(Class::GroupsGroup)
                    .end(StatusTag::new(agent.status));
                let row = match agent.r#where {
                    Some(place) => row.meta(place),
                    None => row,
                };
                let selector = id.to_string();
                let el = div().id(id).debug_selector(|| selector).child(row);
                if draggable {
                    let value = AgentDrag {
                        id: agent.id.clone(),
                    };
                    el.cursor_grab().on_drag(value, move |_, _, _, cx| {
                        cx.new(|_| DraggedAgent { role: role.clone() })
                    })
                } else {
                    el
                }
            });
            let block = div().child(head).children(empty).children(agents);
            if i > 0 {
                block.mt(space::s5(cx))
            } else {
                block
            }
        });
        div()
            .child(Heading::new(self.title).class_name(Class::ListTitle))
            .children(groups)
    }
}
