//! The open agent screen and its reads while the window is active.

use super::Project;
use crate::composites::issues::agent_pane::AgentPane;
use gpui::{Context, SharedString};
use std::time::Duration;
use temet_work_view::ids::AgentId;
use temet_work_view::view::{Agent, StateWord};
use temet_work_view::{Command, Reply};

/// Why a session can be neither read nor stopped while the daemon is away.
const AWAY: &str = "The daemon does not answer, so this session can't be read or stopped now.";

impl Project {
    /// Opens a live agent's screen and reads it while this pane remains open.
    pub fn go_to_session(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(agent) = self
            .selected
            .as_ref()
            .and_then(|key| self.view.details.get(key))
            .and_then(|d| {
                d.agents
                    .iter()
                    .find(|a| a.id.0 == id && a.state != StateWord::Ended)
            })
            .cloned()
        else {
            return;
        };
        self.open_session(agent, cx);
    }

    /// Opens `agent`'s pane and reads its screen each second while the pane is open and there is
    /// one to read ([`Project::screen_read`]).
    pub(super) fn open_session(&mut self, agent: Agent, cx: &mut Context<Self>) {
        self.back_to_issue();
        if agent.state == StateWord::Ended {
            self.agent_pane = Some(AgentPane::new(agent, "The session has ended"));
            self.changed(cx);
            return;
        }
        self.agent_pane = Some(AgentPane {
            read: false,
            ..AgentPane::new(agent, "Reading screen…")
        });
        let generation = self.screen_generation;
        self.screen_timer = Some(cx.spawn(async move |page, cx| {
            loop {
                let Ok(task) = page.update(cx, |page, cx| page.screen_read(cx)) else {
                    break;
                };
                if let Some(task) = task {
                    let answer = task.await;
                    if page
                        .update(cx, |page, cx| {
                            if generation != page.screen_generation || !page.session_open() {
                                return;
                            }
                            let Some(pane) = page.agent_pane.as_mut() else {
                                return;
                            };
                            match answer {
                                Ok(Reply::Done { text }) => {
                                    pane.screen = text.into();
                                    pane.read = true;
                                    pane.problem = None;
                                }
                                Ok(Reply::Refused { why, .. }) | Err(why) => {
                                    pane.problem = Some(why.into())
                                }
                                _ => pane.problem = Some("The daemon returned no screen".into()),
                            }
                            page.changed(cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        }));
        self.changed(cx);
    }

    /// Returns to the issue and cancels the screen's timer.
    pub fn back_to_issue(&mut self) {
        self.screen_timer = None;
        self.screen_generation = self.screen_generation.wrapping_add(1);
        self.agent_pane = None;
        self.dirty = true;
    }

    /// Shows a screen supplied by the screenshot fixture.
    pub fn show_agent_screen(&mut self, agent: temet_work_view::view::Agent, screen: SharedString) {
        self.back_to_issue();
        self.agent_pane = Some(AgentPane::new(agent, screen));
    }

    /// The open agent's pane as it is drawn, with what became of a person's stop of it, and why
    /// its last read failed or why it can be neither read nor stopped now.
    pub fn agent_pane(&self) -> Option<AgentPane> {
        let mut pane = self.agent_pane.clone()?;
        let stop = self.stop_state(&pane.agent.id.0);
        pane.stopping = stop.is_some_and(|stop| stop.pending);
        pane.stop_error = stop.and_then(|stop| stop.error.clone());
        pane.agent.stopped_by_person |= self.stopped.contains(pane.agent.id.0.as_str());
        let away = self.session_away();
        pane.open = pane.runs() && away.is_none();
        if !pane.open {
            pane.problem = away.filter(|_| pane.runs()).map(Into::into);
        }
        Some(pane)
    }

    /// Why no session of this board can be read or stopped now.
    fn session_away(&self) -> Option<&'static str> {
        if self.view.daemon.answering {
            self.daemons.only_shown
        } else {
            Some(AWAY)
        }
    }

    /// Whether the open agent runs, and the window can read its screen and stop it.
    fn session_open(&self) -> bool {
        self.agent_pane().is_some_and(|pane| pane.open)
    }

    /// Sends a person's resume and shows the daemon's answer in a toast.
    pub fn resume_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        self.send(
            Command::ResumeAgent {
                at: None,
                agent: AgentId::new(id),
            },
            None,
            cx,
        );
        self.changed(cx);
    }

    /// Reads the open agent's screen: nothing while the window is not active, the agent has ended
    /// or was stopped, or the daemon can't be asked.
    fn screen_read(&self, cx: &mut Context<Self>) -> Option<gpui::Task<Result<Reply, String>>> {
        if !self.window_active || !self.session_open() {
            return None;
        }
        let pane = self.agent_pane.as_ref()?;
        let reader = self.reader.as_ref()?;
        Some(reader(
            Command::Screen {
                agent: pane.agent.id.clone(),
            },
            cx,
        ))
    }
}
