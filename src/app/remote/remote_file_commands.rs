//! Remote file work reuses the process file writer. Values and secrets have no Debug output.
mod detection;
mod failure;
mod mutation;
mod status;
use crate::app::{files::file_writer::command, services::AppServices};
pub(crate) use detection::sink as detection_sink;
pub(crate) use failure::Failure;
pub(crate) use mutation::{Output, Request, Ticket, Value, submit};
use serde_json::Value as Json;
use std::path::Path;
use tasty_ipc::protocol::JsonRpcResponse;

pub(crate) fn poll(ticket: &Ticket) -> Option<Result<Output, Failure>> {
    ticket
        .poll()
        .map(|result| result.map_err(Failure::Transport).and_then(|value| value))
}
/// Reads the profile, passkey or SSH config files on the file worker and answers with the result.
/// `work` runs behind earlier writes, so an answer includes every change accepted before it. It
/// receives the data root, which is resolved here on the calling thread.
pub(crate) fn read(
    core: &AppServices,
    id: Json,
    work: impl FnOnce(Option<&Path>) -> Json + Send + 'static,
    finish: impl FnOnce(&AppServices, Json, Json) -> JsonRpcResponse + Send + 'static,
) -> JsonRpcResponse {
    let home = tasty_utils::path::tasty_home();
    let ticket = match command::submit(
        core.file_command_queue().as_ref(),
        256,
        move || {
            tasty_utils::loop_thread::assert_may_wait("remote profile file read");
            work(home.as_deref())
        },
        command::value_bytes,
    ) {
        Ok(ticket) => ticket,
        Err(error) => return Failure::Transport(error).response(id),
    };
    let answer_id = id.clone();
    core.reply_with_file(
        id,
        move || ticket.poll(),
        move |core, result| match result {
            Ok(value) => finish(core, answer_id, value),
            Err(error) => Failure::Transport(error).response(answer_id),
        },
    )
}
/// Reads the SSH config and every file it includes on its own thread: an include may name a pipe or
/// a stalled mount, which must not hold the saves on the file worker.
fn read_apart<T: Send + 'static>(
    core: &AppServices,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<std::sync::mpsc::Receiver<T>, Failure> {
    let (done, result) = std::sync::mpsc::sync_channel(1);
    let wake = core.reply_wake();
    std::thread::Builder::new()
        .name("ssh-config-read".into())
        .spawn(move || {
            tasty_utils::loop_thread::assert_may_wait("SSH config read");
            if done.send(work()).is_ok() {
                wake();
            }
        })
        .map_err(|error| Failure::Read(error.to_string()))?;
    Ok(result)
}
fn arrived<T>(result: &std::sync::mpsc::Receiver<T>) -> Option<Result<T, Failure>> {
    use std::sync::mpsc::TryRecvError;
    match result.try_recv() {
        Ok(value) => Some(Ok(value)),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => {
            Some(Err(Failure::Read("the SSH config read stopped".into())))
        }
    }
}
/// Answers with what `work` read from the SSH config. `work` receives the data root as in [`read`].
pub(crate) fn read_ssh_config(
    core: &AppServices,
    id: Json,
    work: impl FnOnce(Option<&Path>) -> Json + Send + 'static,
) -> JsonRpcResponse {
    let home = tasty_utils::path::tasty_home();
    let result = match read_apart(core, move || work(home.as_deref())) {
        Ok(result) => result,
        Err(error) => return error.response(id),
    };
    let answer_id = id.clone();
    core.reply_with_file(
        id,
        move || arrived(&result),
        move |_, result| match result {
            Ok(value) => JsonRpcResponse::success(answer_id, value),
            Err(error) => error.response(answer_id),
        },
    )
}
/// Reads the SSH config, then inserts the profile for `from` in one ordered command.
pub(crate) fn import(
    core: &AppServices,
    id: Json,
    from: String,
    name: String,
    label: Option<String>,
) -> JsonRpcResponse {
    enum Stage {
        Reading(std::sync::mpsc::Receiver<Vec<tasty_remote_profiles::SshConfigHost>>),
        Saving(Ticket),
    }
    let mut stage = match read_apart(core, tasty_remote_profiles::enumerate_hosts) {
        Ok(hosts) => Stage::Reading(hosts),
        Err(error) => return error.response(id),
    };
    let queue = core.file_command_queue();
    let answer_id = id.clone();
    let (alias, saved_as) = (from.clone(), name.clone());
    core.reply_with_file(
        id,
        move || {
            if let Stage::Reading(hosts) = &stage {
                let request = match arrived(hosts)? {
                    Ok(hosts) => Request::Import {
                        hosts,
                        from: from.clone(),
                        name: name.clone(),
                        label: label.clone(),
                    },
                    Err(error) => return Some(Err(error)),
                };
                match mutation::submit_to(queue.as_ref(), request) {
                    Ok(ticket) => stage = Stage::Saving(ticket),
                    Err(error) => return Some(Err(error)),
                }
            }
            match &stage {
                Stage::Saving(ticket) => poll(ticket),
                Stage::Reading(_) => None,
            }
        },
        move |_, result| match result {
            Ok(_) => JsonRpcResponse::success(
                answer_id,
                serde_json::json!({"saved":true,"name":saved_as,"from":alias,"detecting":false}),
            ),
            Err(error) => error.response(answer_id),
        },
    )
}
pub(crate) fn reply(
    core: &AppServices,
    id: Json,
    request: Request,
    finish: impl FnOnce(&AppServices, Json, Output) -> JsonRpcResponse + Send + 'static,
) -> JsonRpcResponse {
    let ticket = match submit(core, request) {
        Ok(ticket) => ticket,
        Err(error) => return error.response(id),
    };
    let answer_id = id.clone();
    core.reply_with_file(
        id,
        move || poll(&ticket),
        move |core, result| match result {
            Ok(output) => finish(core, answer_id, output),
            Err(error) => error.response(answer_id),
        },
    )
}
