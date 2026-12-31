//! One draft per task run and workflow slot. Scope a submitted result to the wait that produced it.
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;
use tasty_agent::task::AnswerRefusal;
use tasty_agent::task::input_wait::{Responder, WaitClosed};
use tasty_ui_widgets::{WaitAnswer, WaitDraft};

use super::model::{InputWaitData, WaitClosedWhy, WorkflowNodeData};
use crate::app::services::task_answer::SendError;
use crate::i18n::{t, t_fmt};
use crate::intent::Intent;

#[derive(Default)]
pub(super) struct Answers(HashMap<(String, String), Answer>);

pub(super) struct Answer {
    pub wait: InputWaitData,
    pub draft: WaitDraft,
    state: State,
}

enum State {
    Idle,
    Ready,
    Sending(Instant, Receiver<Result<(), SendError>>),
    Sent,
    AlreadyAnswered(String),
    Closed(Option<WaitClosedWhy>),
    Invalid,
    Failed(String),
}

impl Answers {
    /// A closed wait disappears from the next poll, sometimes before the write receipt arrives.
    pub fn for_node(&mut self, node: &WorkflowNodeData) -> Option<&mut Answer> {
        let task = (node.task_run.clone()?, node.id.clone());
        if let Some(wait) = &node.wait {
            let a = self.0.entry(task).or_insert_with(|| Answer::new(wait));
            if a.wait.wait_id != wait.wait_id {
                *a = Answer::new(wait);
            } else if matches!(
                a.state,
                State::Idle | State::Ready | State::Invalid | State::Failed(_)
            ) && a.wait != *wait
            {
                a.wait.clone_from(wait);
            }
            return Some(a);
        }
        if node.awaiting().is_some() {
            // A new provider question takes precedence over an earlier receipt.
            return None;
        }
        self.0.get_mut(&task).filter(|a| {
            matches!(
                a.state,
                State::Sending(..) | State::Sent | State::AlreadyAnswered(_) | State::Closed(_)
            )
        })
    }

    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        for a in self.0.values_mut() {
            changed |= a.poll();
        }
        changed
    }

    pub fn send(&mut self, task: String, slot: String) -> Option<Intent> {
        self.0.get_mut(&(task.clone(), slot))?.send(task)
    }
}

impl Answer {
    fn new(wait: &InputWaitData) -> Self {
        Self {
            wait: wait.clone(),
            draft: WaitDraft::default(),
            state: State::Idle,
        }
    }

    pub fn edit(&mut self) {
        self.state = if self.draft.ready(!self.wait.choices.is_empty()) {
            State::Ready
        } else {
            State::Idle
        };
    }

    pub fn display(&self) -> WaitAnswer<'_> {
        match &self.state {
            State::Idle | State::Ready => WaitAnswer::Editing,
            State::Sending(since, _) => WaitAnswer::Sending(since.elapsed()),
            State::Sent => WaitAnswer::Sent,
            State::AlreadyAnswered(line) => WaitAnswer::AlreadyAnswered(line),
            State::Closed(reason) => WaitAnswer::Closed(reason.map(WaitClosedWhy::text)),
            State::Invalid => WaitAnswer::Invalid,
            State::Failed(reason) => WaitAnswer::Failed(reason),
        }
    }

    fn send(&mut self, task_run: String) -> Option<Intent> {
        if !matches!(self.state, State::Ready | State::Failed(_)) {
            return None;
        }
        let (reply, rx) = mpsc::channel();
        self.state = State::Sending(Instant::now(), rx);
        let choice = self.draft.choice.clone();
        let comment = (choice.is_some() && !self.draft.text.trim().is_empty())
            .then(|| self.draft.text.clone());
        let text = choice.is_none().then(|| self.draft.text.clone());
        Some(Intent::AnswerTaskQuestion {
            task_run,
            wait_id: self.wait.wait_id.clone(),
            choice,
            comment,
            text,
            reply,
        })
    }

    fn poll(&mut self) -> bool {
        let State::Sending(_, rx) = &self.state else {
            return false;
        };
        use SendError::Refused;
        self.state = match rx.try_recv() {
            Ok(Err(SendError::Failed(message))) => {
                State::Failed(t_fmt("workflow.input.rejected.send_failed", &message))
            }
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                tracing::warn!(wait_id=%self.wait.wait_id,"task answer write ended without a reply");
                State::Ready
            }
            Ok(Ok(())) => State::Sent,
            Ok(Err(Refused(AnswerRefusal::AlreadyAnswered { answer, by }))) => {
                self.draft = recorded(answer, !self.wait.choices.is_empty());
                let by = match &by {
                    Some(Responder::Agent { id }) => id.as_str(),
                    _ => t("workflow.input.sent_by_you"),
                };
                State::AlreadyAnswered(t_fmt("workflow.input.rejected.already_answered", by))
            }
            Ok(Err(Refused(AnswerRefusal::WaitClosed { reason, .. }))) => {
                State::Closed(match reason {
                    WaitClosed::Cancelled => Some(WaitClosedWhy::Cancelled),
                    WaitClosed::InputTimeout => Some(WaitClosedWhy::InputTimeout),
                    WaitClosed::HostRestart => Some(WaitClosedWhy::HostRestart),
                    WaitClosed::AttemptEnded => Some(WaitClosedWhy::AttemptEnded),
                    WaitClosed::Answered => None,
                })
            }
            Ok(Err(Refused(AnswerRefusal::NotWaiting | AnswerRefusal::SelfAnswer))) => {
                State::Closed(None)
            }
            Ok(Err(Refused(AnswerRefusal::InvalidAnswer(_)))) => State::Invalid,
        };
        true
    }
}

fn recorded(answer: Option<serde_json::Value>, choice: bool) -> WaitDraft {
    use serde_json::Value;
    let Some(value) = answer else {
        return WaitDraft::default();
    };
    if choice {
        WaitDraft {
            choice: value
                .get("choice")
                .and_then(Value::as_str)
                .map(str::to_owned),
            text: value
                .get("comment")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
        }
    } else {
        WaitDraft {
            choice: None,
            text: match value {
                Value::String(text) => text,
                _ => value.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::ui::surface::workflow_graph::model::{
        WaitFrom, WaitOwner, WorkflowStatus, fixtures::chain,
    };
    fn wait() -> InputWaitData {
        InputWaitData {
            from: WaitFrom::Node,
            wait_id: "1.1".into(),
            owner: WaitOwner::User,
            handoff: None,
            since: 0,
            prompt: "Ship?".into(),
            choices: vec![("yes".into(), Some("Release".into()))],
            deadline_ms: None,
            answer_command: "answer".into(),
        }
    }
    fn ready() -> Answer {
        let mut a = Answer::new(&wait());
        a.draft.choice = Some("yes".into());
        a.edit();
        a
    }
    fn respond(a: &mut Answer, result: Result<(), AnswerRefusal>) {
        let Intent::AnswerTaskQuestion { reply, .. } = a.send("run".into()).unwrap() else {
            panic!()
        };
        assert!(a.send("run".into()).is_none());
        reply.send(result.map_err(SendError::Refused)).unwrap();
        assert!(a.poll());
    }

    #[test]
    fn a_network_failure_keeps_the_draft_for_retry() {
        crate::i18n::init("en");
        let mut a = ready();
        let Intent::AnswerTaskQuestion { reply, .. } = a.send("run".into()).unwrap() else {
            panic!()
        };
        reply
            .send(Err(SendError::Failed("offline".into())))
            .unwrap();
        assert!(a.poll());
        assert!(matches!(a.display(), WaitAnswer::Failed(reason) if reason.contains("offline")));
        assert!(
            matches!(a.send("run".into()), Some(Intent::AnswerTaskQuestion {choice: Some(key), ..}) if key=="yes")
        );
    }

    #[test]
    fn choice_needs_a_key_and_only_sends_a_nonempty_comment() {
        let mut a = Answer::new(&wait());
        a.draft.text = "today".into();
        a.edit();
        assert!(a.send("run".into()).is_none());
        a.draft.choice = Some("yes".into());
        a.edit();
        let Intent::AnswerTaskQuestion {
            choice,
            comment,
            text,
            reply,
            ..
        } = a.send("run".into()).unwrap()
        else {
            panic!()
        };
        assert_eq!(choice.as_deref(), Some("yes"));
        assert_eq!(comment.as_deref(), Some("today"));
        assert_eq!(text, None);
        drop(reply);
        assert!(a.poll());
        assert!(matches!(a.state, State::Ready));
        assert_eq!(a.draft.text, "today");
        a.draft.text.clear();
        assert!(matches!(
            a.send("run".into()),
            Some(Intent::AnswerTaskQuestion { comment: None, .. })
        ));
    }

    #[test]
    fn text_needs_non_whitespace_and_survives_sending() {
        let mut a = Answer::new(&wait());
        a.wait.choices.clear();
        a.draft.text = "  ".into();
        a.edit();
        assert!(a.send("run".into()).is_none());
        a.draft.text = "go".into();
        a.edit();
        let Intent::AnswerTaskQuestion {
            choice,
            comment,
            text,
            reply,
            ..
        } = a.send("run".into()).unwrap()
        else {
            panic!()
        };
        assert!(choice.is_none() && comment.is_none());
        assert_eq!(text.as_deref(), Some("go"));
        reply.send(Ok(())).unwrap();
        assert!(a.poll());
        assert_eq!(a.display(), WaitAnswer::Sent);
        assert_eq!(a.draft.text, "go");
    }

    #[test]
    fn refusals_show_the_recorded_answer_or_reason_and_allow_invalid_edits() {
        crate::i18n::init("en");
        let mut a = ready();
        respond(&mut a, Err(AnswerRefusal::InvalidAnswer("bad".into())));
        assert_eq!(a.display(), WaitAnswer::Invalid);
        a.draft.text = "updated".into();
        a.edit();
        assert!(matches!(a.state, State::Ready));
        respond(
            &mut a,
            Err(AnswerRefusal::AlreadyAnswered {
                by: Some(Responder::Agent {
                    id: "claude_s7".into(),
                }),
                answer: Some(serde_json::json!({"choice":"no","comment":"hold"})),
            }),
        );
        assert_eq!(
            a.display(),
            WaitAnswer::AlreadyAnswered("claude_s7 already answered this question.")
        );
        assert_eq!(a.draft.text, "hold");
        assert_eq!(a.draft.choice.as_deref(), Some("no"));
        let mut a = ready();
        respond(
            &mut a,
            Err(AnswerRefusal::WaitClosed {
                reason: WaitClosed::AttemptEnded,
                settled: None,
            }),
        );
        assert_eq!(
            a.display(),
            WaitAnswer::Closed(Some(t("workflow.input.closed.attempt_ended")))
        );
        let mut a = ready();
        respond(&mut a, Err(AnswerRefusal::NotWaiting));
        assert_eq!(a.display(), WaitAnswer::Closed(None));
    }

    #[test]
    fn a_new_master_attempt_reopens_the_form_for_the_same_leaf_wait() {
        use tasty_agent::task::input_wait::remote_wait_id;
        let mut node = chain("example", &[("ask", WorkflowStatus::Running)])
            .current
            .unwrap()
            .nodes
            .remove(0);
        node.task_run = Some("task".into());
        let question = |number| InputWaitData {
            wait_id: remote_wait_id(number, Some("ask"), "1.1"),
            ..wait()
        };
        node.wait = Some(question(1));
        let mut answers = Answers::default();
        let a = answers.for_node(&node).unwrap();
        a.draft.choice = Some("yes".into());
        a.edit();
        respond(a, Ok(()));
        assert_eq!(a.display(), WaitAnswer::Sent);
        node.wait = Some(question(2));
        let next = answers.for_node(&node).unwrap();
        assert_eq!(next.display(), WaitAnswer::Editing);
        assert_eq!(next.draft, WaitDraft::default());
    }

    #[test]
    fn results_outlive_the_open_wait_but_never_replace_a_new_question() {
        let mut node = chain("example", &[("ask", WorkflowStatus::Running)])
            .current
            .unwrap()
            .nodes
            .remove(0);
        node.task_run = Some("task".into());
        node.wait = Some(wait());
        let mut answers = Answers::default();
        let a = answers.for_node(&node).unwrap();
        a.draft.choice = Some("yes".into());
        a.edit();
        respond(a, Ok(()));
        node.wait = None;
        assert_eq!(answers.for_node(&node).unwrap().display(), WaitAnswer::Sent);
        node.wait = Some(InputWaitData {
            wait_id: "1.2".into(),
            ..wait()
        });
        assert_eq!(answers.for_node(&node).unwrap().draft, WaitDraft::default());
    }
}
