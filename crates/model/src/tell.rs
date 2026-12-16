//! Messages between the agents of one issue (`temet-work tell`). A message moves
//! no stage; it is taken by a working recipient ([`World::hear`]), else typed once
//! its turn ends, or resumes the role's last session when none runs.

use crate::ids::AgentId;
use crate::model::{Exchange, Issue, Message, PeerMessage, PeerQuestions, Role};

/// A message may become a resumed session's first prompt, one process
/// argument. Leave room for its sender and reply instructions below the
/// same 100 KiB budget as the other briefs. Longer findings belong in notes.
pub const MESSAGE_BYTES: usize = 64 * 1024;

/// The most message text one [`World::hear`] takes.
pub const HEAR_BYTES: usize = 9_000;

/// What goes between two messages given at once.
pub const SEPARATOR: &str = "\n\n";

impl PeerQuestions {
    /// Whether the role has an outstanding question.
    pub fn waits_for(&self, role: Role) -> bool {
        self.waiting.contains_key(&role)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

pub const PAGE: usize = 20;

impl Issue {
    pub fn plain_messages(&self) -> impl Iterator<Item = &Message> {
        let indexed = !self.peers.is_empty();
        let len = if indexed {
            self.peers.plain.len()
        } else {
            self.messages.len()
        };
        (0..len).map(move |n| &self.messages[if indexed { self.peers.plain[n] } else { n }])
    }

    pub fn peer_page(&self, before: Option<u32>) -> impl Iterator<Item = (usize, &Exchange)> {
        let end = before.map_or(usize::MAX, |n| n.saturating_sub(1) as usize);
        self.peers
            .entries
            .iter()
            .enumerate()
            .take(end)
            .rev()
            .take(PAGE + 1)
            .map(|(index, q)| (index + 1, q))
    }

    pub fn keep_message(&mut self, message: &Message, at: u64) -> bool {
        if self.messages.iter().any(|m| m.n == message.n) {
            return false;
        }
        let pos = self.messages.len();
        match message.peer {
            Some(PeerMessage::Question(n)) => {
                if n as usize != self.peers.entries.len() + 1 {
                    return false;
                }
                if self.peers.is_empty() {
                    self.peers.plain.extend(0..pos);
                    self.peers
                        .pending
                        .extend(self.messages.iter().enumerate().filter_map(|(pos, m)| {
                            (m.heard_by.is_none() && m.not_heard.is_none()).then_some(pos)
                        }));
                }
                self.peers
                    .open
                    .entry(message.to)
                    .or_default()
                    .insert(self.peers.entries.len());
                *self.peers.waiting.entry(message.from_role).or_default() += 1;
                self.peers.entries.push(Exchange {
                    question: pos,
                    answer: None,
                    closed: None,
                });
            }
            Some(PeerMessage::Answer(n)) => {
                let Some(index) = n.checked_sub(1).map(|x| x as usize) else {
                    return false;
                };
                let Some(q) = self.peers.entries.get(index) else {
                    return false;
                };
                let asked = &mut self.messages[q.question];
                if asked.to != message.from_role
                    || asked.from_role != message.to
                    || q.answer.is_some()
                    || q.closed.is_some()
                {
                    return false;
                }
                asked.heard_by.get_or_insert_with(|| message.from.clone());
                self.settle_peer(index, Some(pos), None);
            }
            None if !self.peers.is_empty() => self.peers.plain.push(pos),
            None => {}
        }
        if !self.peers.is_empty() {
            self.peers.pending.insert(pos);
        }
        self.messages.push(Message {
            at,
            heard_by: None,
            not_heard: None,
            ..message.clone()
        });
        true
    }

    fn settle_peer(&mut self, index: usize, answer: Option<usize>, reason: Option<String>) {
        let q = &mut self.peers.entries[index];
        let asked = &self.messages[q.question];
        if !self
            .peers
            .open
            .get_mut(&asked.to)
            .is_some_and(|set| set.remove(&index))
        {
            return;
        }
        self.peers.pending.remove(&q.question);
        q.answer = answer;
        q.closed = reason;
        if let Some(count) = self.peers.waiting.get_mut(&asked.from_role) {
            *count -= 1;
            if *count == 0 {
                self.peers.waiting.remove(&asked.from_role);
            }
        }
    }

    pub fn failed_delivery(&mut self, pos: usize, why: &str) {
        let m = &mut self.messages[pos];
        if m.heard_by.is_some() || m.not_heard.is_some() {
            return;
        }
        self.peers.pending.remove(&pos);
        m.not_heard = Some(why.to_string());
        if let Some(PeerMessage::Question(n)) = m.peer {
            self.settle_peer(n as usize - 1, None, Some(why.to_string()));
        }
    }

    pub fn finish_questions(&mut self, role: Role, heard_by: Option<&AgentId>, why: &str) {
        let Some(open) = self.peers.open.get(&role) else {
            return;
        };
        for index in open.clone() {
            let q = &self.peers.entries[index];
            let m = &self.messages[q.question];
            if heard_by.is_some() && m.heard_by.as_ref() != heard_by {
                continue;
            }
            if m.heard_by.is_none() {
                self.failed_delivery(q.question, why);
            } else {
                self.settle_peer(index, None, Some(why.to_string()));
            }
        }
    }

    pub fn close_peers(&mut self, why: &str) {
        if !self.peers.waiting.is_empty() || !self.peers.pending.is_empty() {
            for role in [Role::Author, Role::Reviewer, Role::Refiner, Role::Arbiter] {
                self.lose_recipient(role, why);
            }
        }
    }

    pub fn lose_recipient(&mut self, role: Role, why: &str) {
        self.finish_questions(role, None, why);
        for pos in self.peers.pending.clone() {
            if self.messages[pos].to == role && self.messages[pos].peer.is_some() {
                self.failed_delivery(pos, why);
            }
        }
    }
}
