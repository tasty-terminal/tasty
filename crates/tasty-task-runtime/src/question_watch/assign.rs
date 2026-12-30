//! 답할 세션이 있으면 한 번 전달하고, 세션이 사라지거나 시간이 지나면 사용자에게 넘긴다.

use serde_json::{Value, json};
use tasty_agent::task::HandoffOutcome;
use tasty_agent::task::agent::{check_provider, question_message};
use tasty_agent::task::input_wait::{Handoff, HandoffReason, InputWait};
use tasty_agent::{Task, TaskStore};
use tasty_memory::HOST_OWNER;

use super::{AnswerSession, Answerer, Owner, Told, owner_of, question_view, with_place};
use crate::runner_host::{LateCall, PluginCallError, RunnerContext};

pub(super) fn for_user(
    ctx: &RunnerContext,
    task: &Task,
    told: &mut Told,
    now: u64,
) -> Option<Value> {
    let place = told.place.as_ref();
    let handoff = match owner_of(task, place) {
        Owner::User => return Some(with_place(task, question_view(task, now)?, place)),
        Owner::Unbound(role) => automatic(role, HandoffReason::NoSession, now, None),
        Owner::Agent(answerer, session) => {
            let attempt = task.attempt.as_ref()?;
            let wait = attempt.input_wait.as_ref()?;
            let (reason, note) = if attempt
                .agent
                .as_ref()
                .is_some_and(|a| a.surface_id == session.surface_id)
            {
                (HandoffReason::NoSession, None)
            } else if now >= wait.opened_at.saturating_add(answerer.handoff_after_ms) {
                (HandoffReason::Timeout, None)
            } else {
                let error =
                    deliver(ctx, task, wait, answerer, session, &mut told.delivered).err()?;
                (HandoffReason::NoSession, Some(error))
            };
            automatic(&answerer.role, reason, now, note)
        }
    };
    announce_handoff(ctx, task, told, handoff)
}

fn automatic(role: &str, reason: HandoffReason, at: u64, note: Option<String>) -> Handoff {
    Handoff {
        reason,
        role: role.into(),
        at,
        note,
        by: None,
    }
}

fn announce_handoff(
    ctx: &RunnerContext,
    task: &Task,
    told: &Told,
    handoff: Handoff,
) -> Option<Value> {
    let (ws, id, key, now) = (
        task.workspace_id,
        task.id.clone(),
        told.key.clone(),
        handoff.at,
    );
    let result = ctx.with_memory(move |mem| {
        TaskStore::new(mem, HOST_OWNER).hand_over_input(ws, &id, &key, handoff.clone(), now)
    });
    match result {
        Ok(HandoffOutcome::Changed(updated)) => Some(with_place(
            &updated,
            question_view(&updated, now)?,
            told.place.as_ref(),
        )),
        // 답·취소·직접 넘김이 앞섰다. 다음 tick 의 기록을 따른다.
        Ok(_) => None,
        Err(error) => {
            tracing::warn!(%error, task_id = %task.id, "could not hand the question to the user");
            None
        }
    }
}

fn retry(ctx: &RunnerContext, error: &PluginCallError) -> bool {
    error.is_host_slow()
        || ctx.host_going_off()
        || matches!(error, PluginCallError::Uninitialized)
        || matches!(error, PluginCallError::Inject(e) if e.refused_at_shutdown())
}

/// 전달 뒤에도 세션 종료를 확인한다. 확정된 실패만 사용자에게 넘긴다.
fn deliver(
    ctx: &RunnerContext,
    task: &Task,
    wait: &InputWait,
    answerer: &Answerer,
    session: &AnswerSession,
    delivered: &mut bool,
) -> Result<(), String> {
    let AnswerSession {
        provider,
        surface_id,
    } = session;
    check_provider(provider)?;
    let state = match ctx.dispatch_plugin(
        &format!("{provider}.state"),
        json!({"surface_id": surface_id}),
    ) {
        Ok(value) => value,
        Err(e) if retry(ctx, &e) => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    match state["state"].as_str() {
        Some("exited") | None => {
            return Err(format!(
                "{provider} session on surface {surface_id} is unavailable"
            ));
        }
        Some("idle") if !*delivered && !ctx.host_going_off() => {}
        _ => return Ok(()),
    }
    let message = question_message(task, wait, &answerer.role, answerer.handoff_after_ms);
    let sent = ctx.dispatch_plugin_keeping_late_answer(
        &format!("{provider}.tell"),
        json!({"surface_id":surface_id, "message":message}),
    );
    match sent {
        Ok(_) | Err(LateCall::Pending(_)) => *delivered = true,
        Err(LateCall::Failed(e)) if retry(ctx, &e) => {}
        Err(LateCall::Failed(e)) => return Err(e.to_string()),
    }
    Ok(())
}
