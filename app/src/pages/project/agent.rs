//! The open agent screen and its reads while the window is active.

use super::Project;
use crate::composites::issues::agent_pane::AgentPane;
use gpui::{Context, SharedString};
use std::time::Duration;
use temet_work_view::ids::AgentId;
use temet_work_view::view::{Agent, StateWord};
use temet_work_view::{Command, Reply};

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

    /// Opens `agent`'s pane and reads its screen each second while the pane is open; an ended
    /// agent has no screen to read.
    pub(super) fn open_session(&mut self, agent: Agent, cx: &mut Context<Self>) {
        self.back_to_issue();
        if agent.state == StateWord::Ended {
            self.agent_pane = Some(AgentPane {
                agent,
                screen: "The session has ended".into(),
                problem: None,
            });
            self.changed(cx);
            return;
        }
        self.agent_pane = Some(AgentPane {
            agent,
            screen: "Reading screen…".into(),
            problem: None,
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
                            if generation != page.screen_generation {
                                return;
                            }
                            let Some(pane) = page.agent_pane.as_mut() else {
                                return;
                            };
                            match answer {
                                Ok(Reply::Done { text }) => {
                                    pane.screen = text.into();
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

    /// The open agent's screen, including its last read failure.
    pub fn agent_pane(&self) -> Option<&AgentPane> {
        self.agent_pane.as_ref()
    }

    /// Shows a screen supplied by the screenshot fixture.
    pub fn show_agent_screen(&mut self, agent: temet_work_view::view::Agent, screen: SharedString) {
        self.back_to_issue();
        self.agent_pane = Some(AgentPane {
            agent,
            screen,
            problem: None,
        });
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

    fn screen_read(&self, cx: &mut Context<Self>) -> Option<gpui::Task<Result<Reply, String>>> {
        if !self.window_active {
            return None;
        }
        let pane = self.agent_pane.as_ref()?;
        let reader = self.reader.as_ref()?;
        if pane.agent.state == StateWord::Ended {
            return None;
        }
        Some(reader(
            Command::Screen {
                agent: pane.agent.id.clone(),
            },
            cx,
        ))
    }
}
