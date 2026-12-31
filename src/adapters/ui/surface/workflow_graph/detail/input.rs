//! Map the local wait and the current answer receipt to the shared drawer.
use super::super::answer::Answer;
use super::super::model::{InputWaitData, WaitFrom, WaitOwner, format_clock, format_duration_ms};
use super::DetailAction;
use crate::i18n::{t, t_fmt, t_fmt2};
use tasty_agent::task::input_wait::HandoffReason;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{WaitBlock, WaitEvent, WaitNotice, WaitPreview, vspace};

fn owner_notice(wait: &InputWaitData, now: u64) -> (WaitNotice<'static>, Option<u32>) {
    let mut notice = WaitNotice::default();
    let passed = wait.deadline_passed(now);
    let waited = format_duration_ms(now.saturating_sub(wait.since));
    let mut session = None;
    if let WaitOwner::Agent {
        role,
        session: owner,
    } = &wait.owner
    {
        notice
            .lines
            .push(t_fmt2("workflow.input.owner_agent", role, &waited));
        if !passed {
            session = Some(owner.surface_id);
            notice.session = Some(t("workflow.input.owner_agent_session"));
        }
    } else if !passed {
        notice.lines.push(match &wait.from {
            WaitFrom::Node => t_fmt("workflow.input.notice_node", &waited),
            WaitFrom::DeclaredAgent {
                provider,
                surface_id,
            } => {
                session = *surface_id;
                notice.session = session.map(|_| t("workflow.detail.open_session"));
                t_fmt2("workflow.input.notice_declared_agent", provider, &waited)
            }
            WaitFrom::DeclaredRun => t_fmt("workflow.input.notice_declared_run", &waited),
        });
    }
    if let Some(deadline) = wait.deadline_ms.filter(|_| passed) {
        notice.lines.push(t_fmt(
            "workflow.input.deadline_passed_notice",
            &format_clock(deadline),
        ));
    }
    if let Some(h) = &wait.handoff {
        notice.caption = Some((
            t("workflow.input.handoff_caption"),
            match h.reason {
                HandoffReason::Timeout => t_fmt("task_question_notice.timeout", &h.role),
                HandoffReason::NoSession => t_fmt("task_question_notice.no_session", &h.role),
                HandoffReason::HandedOver => t_fmt2(
                    "task_question_notice.handed_over",
                    &h.role,
                    h.note.as_deref().unwrap_or_default(),
                ),
            },
        ));
    }
    (notice, session)
}

fn block<'a>(
    wait: &'a InputWaitData,
    answer: tasty_ui_widgets::WaitAnswer<'a>,
    now: u64,
    remote: bool,
) -> (WaitBlock<'a>, Option<u32>) {
    let (notice, session) = owner_notice(wait, now);
    let passed = wait.deadline_passed(now);
    let deadline = wait.deadline_ms.map(|deadline| {
        let at = format_clock(deadline);
        if passed {
            at
        } else {
            format!(
                "{at} · {}",
                t_fmt(
                    "workflow.input.time_left",
                    &format_duration_ms(deadline.saturating_sub(now))
                )
            )
        }
    });
    let view = WaitBlock {
        t,
        notice,
        prompt: &wait.prompt,
        choices: wait
            .choices
            .iter()
            .map(|(key, label)| (key.as_str(), label.as_deref().unwrap_or_default()))
            .collect(),
        deadline,
        command: &wait.answer_command,
        assigned: wait.owner.role().is_some(),
        passed,
        remote,
        declared_agent: matches!(wait.from, WaitFrom::DeclaredAgent { .. }),
        answer,
        preview: WaitPreview::Live,
    };
    (view, session)
}

pub(super) fn input_wait_block(
    ui: &mut egui::Ui,
    theme: &Theme,
    task: &str,
    answer: &mut Answer,
    now: u64,
    remote: bool,
) -> (Option<DetailAction>, bool) {
    let (view, session) = block(&answer.wait, answer.display(), now, remote);
    let mut draft = answer.draft.clone();
    let response = ui
        .push_id((task, &answer.wait.wait_id), |ui| {
            view.show(ui, theme, &mut draft)
        })
        .inner;
    vspace(ui, theme.spacing_sm);
    let action = match response.event {
        WaitEvent::Session => session.map(DetailAction::OpenSession),
        WaitEvent::Send | WaitEvent::Edited => {
            answer.draft = draft;
            answer.edit();
            (response.event == WaitEvent::Send).then(|| DetailAction::Answer(task.to_owned()))
        }
        WaitEvent::None => None,
    };
    (action, response.text_input_active)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::workflow_query::fixtures::card;
    use tasty_agent::task::input_wait::{Handoff, InputWait, WaitSource};
    use tasty_task_runtime::question_watch::{AnswerSession, Answerer};
    use tasty_ui_widgets::WaitAnswer;

    #[test]
    fn agent_session_handoffs_deadline_and_remote_paths() {
        crate::i18n::init("en");
        let mut c = card("tr", tasty_agent::TaskState::Running);
        c.input_wait = Some(InputWait {
            wait_id: "1.1".into(),
            source: WaitSource::Declared,
            prompt: "Ship?".into(),
            choices: None,
            opened_at: 1,
            deadline_ms: Some(100),
            handoff: None,
        });
        c.provider = Some("codex".into());
        c.surface_id = Some(1);
        let owner = Answerer {
            role: "review".into(),
            session: Some(AnswerSession {
                provider: "claude".into(),
                surface_id: 7,
            }),
            handoff_after_ms: 5,
        };
        let user = InputWaitData::from_card(&c, None, None).unwrap();
        let (local, id) = block(&user, WaitAnswer::Editing, 5, false);
        assert!(local.form() && local.open());
        assert_eq!(id, Some(1));
        let (remote, _) = block(&user, WaitAnswer::Editing, 5, true);
        assert!(!remote.form() && remote.open());
        let (expired, id) = block(&user, WaitAnswer::Editing, 100, false);
        assert!(!expired.form() && !expired.open());
        assert_eq!(id, None);
        let agent = InputWaitData::from_card(&c, None, Some(&owner)).unwrap();
        let (assigned, id) = block(&agent, WaitAnswer::Editing, 5, false);
        assert!(!assigned.form() && !assigned.open());
        assert_eq!(id, Some(7));
        let (expired, id) = block(&agent, WaitAnswer::Editing, 101, false);
        assert_eq!(expired.notice.lines.len(), 2);
        assert!(id.is_none());
        for reason in [
            HandoffReason::Timeout,
            HandoffReason::NoSession,
            HandoffReason::HandedOver,
        ] {
            c.input_wait.as_mut().unwrap().handoff = Some(Handoff {
                reason,
                role: "review".into(),
                note: Some("please check".into()),
                at: 4,
                by: None,
            });
            let handed = InputWaitData::from_card(&c, None, Some(&owner)).unwrap();
            let (v, id) = block(&handed, WaitAnswer::Editing, 6, false);
            assert!(v.form());
            assert_eq!(id, Some(1));
            let (caption, line) = v.notice.caption.unwrap();
            assert_eq!(caption, t("workflow.input.handoff_caption"));
            assert!(line.contains("review"));
            assert_eq!(
                line.contains("please check"),
                reason == HandoffReason::HandedOver
            );
        }
    }
}
