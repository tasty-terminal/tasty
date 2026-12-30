//! 러너가 알린 질문의 열림·닫힘을 알림과 전역 훅으로 옮긴다. GUI와 헤드리스가 같은 규칙을 쓴다.
//! 질문이 열리면 알림 하나를 남기고 `task-question` 훅을 실행한다. 닫히면 그 알림을 읽음으로 돌린다.

use std::collections::HashMap;

use serde_json::Value;
use tasty_task_runtime::event_feed::AgentEvent;

use crate::app::command::{NotificationBelonging, NotificationMerge, NotificationPush};
use crate::i18n::{t, t_fmt};
use crate::notification::NotificationLevel;

/// 알림 본문에 싣는 질문의 최대 글자 수. 전체는 `agent.task_questions`가 준다.
const PROMPT_CHARS: usize = 200;

/// GUI `notification.created` 이벤트의 source.
const SOURCE: &str = "task-question";

/// 알림을 저장하고 훅을 실행하는 쪽.
pub(crate) trait QuestionHost {
    /// 알림을 받을 엔진이 있는가. 없으면 사건을 다음 회차까지 둔다.
    fn ready(&self) -> bool;
    /// 그 surface가 열려 있으면 그것이 속한 workspace.
    fn workspace_of_surface(&self, surface_id: u32) -> Option<u32>;
    fn has_workspace(&self, workspace_id: u32) -> bool;
    /// 새로 만든 알림의 id.
    fn post(&mut self, notice: NotificationPush) -> Option<u64>;
    fn mark_read(&mut self, notification: u64);
    fn fire_hooks(&mut self, question: &Value);
}

/// 실행 id와 그 실행 안의 질문 이름.
type Question = (String, String);

/// 열린 질문마다 만든 알림.
#[derive(Default)]
pub(crate) struct QuestionNotices {
    /// 값은 알림의 id다. 저장하지 못했으면 없다.
    posted: HashMap<Question, Option<u64>>,
    /// 받을 엔진이 없어 미룬 사건.
    waiting: Vec<AgentEvent>,
}

impl QuestionNotices {
    /// 질문 사건을 처리하고 나머지를 받은 순서대로 돌려준다.
    pub(crate) fn handle(
        &mut self,
        host: &mut impl QuestionHost,
        events: Vec<AgentEvent>,
    ) -> Vec<AgentEvent> {
        let (questions, others): (Vec<_>, Vec<_>) = events.into_iter().partition(|event| {
            matches!(
                event,
                AgentEvent::QuestionOpened { .. } | AgentEvent::QuestionClosed { .. }
            )
        });
        self.waiting.extend(questions);
        if !self.waiting.is_empty() && host.ready() {
            for event in std::mem::take(&mut self.waiting) {
                self.apply(host, event);
            }
        }
        others
    }

    fn apply(&mut self, host: &mut impl QuestionHost, event: AgentEvent) {
        match event {
            AgentEvent::QuestionOpened {
                run_id,
                key,
                question,
            } => {
                let asked = (run_id, key);
                if self.posted.contains_key(&asked) {
                    return;
                }
                let notice = notice_of(host, &question);
                let id = host.post(notice);
                self.posted.insert(asked, id);
                host.fire_hooks(&question);
            }
            AgentEvent::QuestionClosed { run_id, key } => {
                if let Some(id) = self.posted.remove(&(run_id, key)).flatten() {
                    host.mark_read(id);
                }
            }
            AgentEvent::TaskFinished { .. } | AgentEvent::BarrierClosed { .. } => {}
        }
    }
}

fn notice_of(host: &impl QuestionHost, question: &Value) -> NotificationPush {
    let id = |key: &str| {
        let id = question[key].as_u64()?;
        u32::try_from(id).ok()
    };
    let surface = id("surface_id");
    let session = surface.and_then(|surface| Some((host.workspace_of_surface(surface)?, surface)));
    let workspace = id("workspace_id").filter(|workspace| host.has_workspace(*workspace));
    let (ws_id, surface_id, belonging) = placement(session, workspace);
    NotificationPush {
        level: NotificationLevel::Info,
        ws_id,
        surface_id,
        title: t("task_question_notice.title").to_string(),
        body: body_of(question),
        source: SOURCE.to_string(),
        merge: NotificationMerge::Separate,
        terminal_event: false,
        belonging,
        sound: true,
    }
}

/// 열린 세션이 물었으면 그 화면에, 아니면 task의 workspace에 속한다. 둘 다 없으면 엔진에 저장한다.
fn placement(
    session: Option<(u32, u32)>,
    workspace: Option<u32>,
) -> (u32, u32, NotificationBelonging) {
    match (session, workspace) {
        (Some((workspace, surface)), _) => (workspace, surface, NotificationBelonging::Workspace),
        (None, Some(workspace)) => (workspace, 0, NotificationBelonging::Workspace),
        (None, None) => (0, 0, NotificationBelonging::Placed),
    }
}

/// task 이름과 질문, 답할 명령. 세션이 자기 화면에서 묻는 질문은 내용과 명령이 없다.
fn body_of(question: &Value) -> String {
    let name = question["name"].as_str().unwrap_or_default();
    let asked = &question["awaiting_input"];
    let (Some(prompt), Some(command)) =
        (asked["prompt"].as_str(), asked["answer_command"].as_str())
    else {
        return t_fmt("task_question_notice.provider_body", name);
    };
    let mut shown: String = prompt.chars().take(PROMPT_CHARS).collect();
    if shown.len() < prompt.len() {
        shown.push('…');
    }
    let handoff = &asked["handoff"];
    let role = handoff["role"].as_str().unwrap_or_default();
    let reason = match handoff["reason"].as_str() {
        Some("timeout") => t_fmt("task_question_notice.timeout", role),
        Some("no_session") => t_fmt("task_question_notice.no_session", role),
        Some("handed_over") => crate::i18n::t_fmt2(
            "task_question_notice.handed_over",
            role,
            handoff["note"].as_str().unwrap_or_default(),
        ),
        _ => return format!("{name}: {shown}\n{command}"),
    };
    format!("{name}: {shown}\n{reason}\n{command}")
}

#[cfg(test)]
#[path = "tests/task_questions_tests.rs"]
mod tests;
