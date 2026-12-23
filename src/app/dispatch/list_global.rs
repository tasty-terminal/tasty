//! 창에 속한 목록을 모든 MainView·parked engine에서 모은다.
//! 새 목록도 이 경로를 사용해야 포커스 창에 따라 결과가 빠지지 않는다.
//! 엔진이 같은 ID 발급기를 사용해 항목 ID가 중복되지 않게 한다.

mod tree;
use serde_json::json;

use crate::app::App;
use crate::app::window_access::engines_mut;
use crate::ipc as host_ipc;
use crate::ipc::handler::{
    extensions::hooks, observe::notification, remote::attach, structure::pane, structure::surface,
    structure::surface_file, structure::workspace, structure::workspace_category,
    terminals::output, terminals::pty,
};
use crate::ipc::protocol::JsonRpcResponse;

/// These lists cover the same attached and parked sessions on either thread.
#[derive(Clone, Copy)]
pub(in crate::app) enum SessionList {
    Workspaces,
    Surfaces,
    Panes,
    Tree,
}
impl SessionList {
    pub(in crate::app) fn for_method(method: &str) -> Option<Self> {
        match method {
            "workspace.list" => Some(Self::Workspaces),
            "surface.list" => Some(Self::Surfaces),
            "pane.list" => Some(Self::Panes),
            "tree" => Some(Self::Tree),
            _ => None,
        }
    }

    pub(in crate::app) fn collect<'a>(
        self,
        id: serde_json::Value,
        params: &serde_json::Value,
        journal: &crate::app::journal::JournalApplication,
        sessions: impl Iterator<
            Item = (
                Option<u64>,
                crate::ipc::request_scope::RequestScope,
                crate::runtime::engine::engine_access::EngineRef<'a>,
            ),
        >,
    ) -> JsonRpcResponse {
        use crate::ipc::window_port::IpcWindow;
        if matches!(self, Self::Tree) && params.get("all").is_some() {
            match params["all"].as_bool() {
                Some(true) => return tree::all(id, journal, sessions),
                Some(false) => {}
                None => return JsonRpcResponse::invalid_params(id, "all must be a boolean"),
            }
        }
        let mut rows = Vec::new();
        for (_, scope, session) in sessions {
            // workflow workspace 를 담은 engine 의 줄에는 `workflow: true` 를 싣는다.
            let workflow = session.persistence.is_workflow();
            let from = rows.len();
            let response = match self {
                Self::Workspaces => workspace::handle_workspace_list(&scope, &session, id.clone()),
                Self::Surfaces => surface::handle_surface_list(&session, id.clone()),
                Self::Tree => {
                    rows.extend(host_ipc::handler::build_engine_tree(
                        scope.presentation(),
                        scope.active_workspace_index(session.core),
                        &session.read(),
                    ));
                    if workflow {
                        for row in &mut rows[from..] {
                            row["workflow"] = serde_json::json!(true);
                        }
                    }
                    continue;
                }
                Self::Panes => {
                    pane::handle_pane_list(scope.presentation(), session.core, id.clone())
                }
            };
            if let Some(serde_json::Value::Array(mut result)) = response.result {
                if workflow && matches!(self, Self::Workspaces) {
                    for row in &mut result {
                        row["workflow"] = serde_json::json!(true);
                    }
                }
                rows.append(&mut result);
            }
        }
        JsonRpcResponse::success(id, serde_json::Value::Array(rows))
    }
}

impl App {
    pub(crate) fn dispatch_list_global(
        &mut self,
        request: &host_ipc::protocol::JsonRpcRequest,
    ) -> Option<JsonRpcResponse> {
        let id = request.id.clone().unwrap_or(serde_json::Value::Null);
        if let Some(list) = SessionList::for_method(&request.method) {
            return Some(
                list.collect(
                    id,
                    &request.params,
                    &self.journal,
                    self.engines()
                        .window_pairs()
                        .map(|(wid, main, engine)| (Some(u64::from(wid)), &main.state, engine))
                        .chain(
                            self.engines()
                                .parked_sessions()
                                .map(|(state, engine)| (None, state, engine)),
                        )
                        .map(|(window, state, engine)| {
                            (
                                window,
                                crate::ipc::request_scope::RequestScope::capture(
                                    state,
                                    engine.core,
                                    None,
                                ),
                                engine,
                            )
                        }),
                ),
            );
        }
        match request.method.as_str() {
            "notification.counts" | "notification.read" => {
                let read = request.method == "notification.read";
                let selected = match crate::ipc::handler::observe::notification_channel::selection(
                    &request.params,
                    read,
                ) {
                    Ok(value) => value,
                    Err(message) => return Some(JsonRpcResponse::invalid_params(id, message)),
                };
                let mut counts = crate::notification::UnreadCounts::default();
                let mut found = selected.id.is_none();
                let mut changed = 0;
                for (_, mut engine) in engines_mut!(self).sessions() {
                    if read {
                        let (has_id, updated) =
                            crate::ipc::handler::observe::notification_channel::acknowledge(
                                &mut engine,
                                &selected,
                            );
                        found |= has_id;
                        changed += updated;
                    } else {
                        counts.add(engine.live.notifications.unread_counts(selected.workspace));
                    }
                }
                if changed > 0 {
                    for (_, main, _) in engines_mut!(self).window_pairs() {
                        main.base.state.dirty = true;
                    }
                }
                Some(if read {
                    crate::ipc::handler::observe::notification_channel::read_response(
                        id, found, changed,
                    )
                } else {
                    crate::ipc::handler::observe::notification_channel::counts_response(id, counts)
                })
            }
            "notification.list" => {
                // A row outside its engine's newest 50 cannot be in the global top 50.
                let rows = one(self.merge_fields(
                    &id,
                    |_c, _s, e, id| notification::handle_notification_list(&e.as_ref(), id),
                    &[],
                ));
                Some(JsonRpcResponse::success(
                    id,
                    json!(notification::latest_notifications(rows)),
                ))
            }
            "pty.list" => {
                Some(self.collect_field(id, "ptys", |_c, _s, e, id| pty::handle_list(e, id)))
            }
            "output.observe_list" => Some(self.collect_field(id, "observers", |c, _s, e, id| {
                output::handle_observe_list(c, &e.as_ref(), id)
            })),
            "surface.file.list" => {
                let kind = match surface_file::kind(&request.params, &id) {
                    Ok(kind) => kind,
                    Err(err) => return Some(err),
                };
                Some(self.collect_field(id, "entries", |_c, _s, e, id| {
                    surface_file::handle_list(&e.as_ref(), id, kind)
                }))
            }
            "workspace_category.list" => Some(self.collect_categories(id)),
            // hook.list의 surface_id는 소유 창 지정이 아닌 필터이므로 각 engine에 그대로 전달한다.
            "hook.list" => {
                let params = request.params.clone();
                Some(self.collect_list(id, move |_c, _s, e, id| {
                    hooks::handle_hook_list(&e.as_ref(), id, &params)
                }))
            }
            "global_hook.list" => Some(self.collect_list(id, |_c, _s, e, id| {
                hooks::handle_global_hook_list(&e.as_ref(), id)
            })),
            // 모든 창·parked engine을 이 호출 안에서 읽는다. 사이에 다른 요청이 끼지 않아 한 시점의 상태다.
            "workspace.overview" => {
                let workspaces = self
                    .engines()
                    .sessions()
                    .flat_map(|(_, engine)| workspace::overview_workspaces(&engine))
                    .collect();
                Some(workspace::overview_response(id, workspaces))
            }
            "attach.list" => Some(self.collect_fields(
                id,
                &["attached", "workspaces", "soft_workspaces", "soft_surfaces"],
                |_c, _s, e, id| attach::handle_list(&e.read(), id),
            )),
            _ => None,
        }
    }

    /// 각 engine의 예약 normal(id 0)만 한 행으로 합친다. 나머지는 공유 ID로 구별한다.
    fn collect_categories(&mut self, id: serde_json::Value) -> JsonRpcResponse {
        let rows = self.merge_fields(
            &id,
            |_c, s, e, id| workspace_category::handle_list(&s.navigation, e, id),
            &[],
        );
        let rows = one(rows);
        JsonRpcResponse::success(id, json!(fold_normal(rows)))
    }

    /// 배열 응답을 합친다.
    fn collect_list<F>(&mut self, id: serde_json::Value, f: F) -> JsonRpcResponse
    where
        F: FnMut(
            &crate::app::services::AppServices,
            &mut crate::state::MainViewState,
            &mut crate::runtime::engine::engine_access::EngineMut<'_>,
            serde_json::Value,
        ) -> JsonRpcResponse,
    {
        let merged = one(self.merge_fields(&id, f, &[]));
        JsonRpcResponse::success(id, json!(merged))
    }

    /// 객체 안의 같은 이름 배열을 합친다.
    fn collect_field<F>(&mut self, id: serde_json::Value, field: &str, f: F) -> JsonRpcResponse
    where
        F: FnMut(
            &crate::app::services::AppServices,
            &mut crate::state::MainViewState,
            &mut crate::runtime::engine::engine_access::EngineMut<'_>,
            serde_json::Value,
        ) -> JsonRpcResponse,
    {
        let merged = one(self.merge_fields(&id, f, &[field]));
        JsonRpcResponse::success(id, json!({ field: merged }))
    }

    /// 한 engine에서 핸들러를 한 번만 호출해 두 배열을 같은 응답에서 꺼낸다.
    fn collect_fields<F>(&mut self, id: serde_json::Value, fields: &[&str], f: F) -> JsonRpcResponse
    where
        F: FnMut(
            &crate::app::services::AppServices,
            &mut crate::state::MainViewState,
            &mut crate::runtime::engine::engine_access::EngineMut<'_>,
            serde_json::Value,
        ) -> JsonRpcResponse,
    {
        let merged = self.merge_fields(&id, f, fields);
        let result = fields
            .iter()
            .zip(merged)
            .map(|(&key, values)| (key.to_owned(), serde_json::Value::Array(values)))
            .collect();
        JsonRpcResponse::success(id, serde_json::Value::Object(result))
    }

    /// engine마다 한 번 호출해 결과를 합친다. fields가 비면 응답 자체가 배열이다.
    /// 필드별로 따로 호출하면 서로 다른 시점의 응답이 섞일 수 있다.
    fn merge_fields<F>(
        &mut self,
        id: &serde_json::Value,
        mut f: F,
        fields: &[&str],
    ) -> Vec<Vec<serde_json::Value>>
    where
        F: FnMut(
            &crate::app::services::AppServices,
            &mut crate::state::MainViewState,
            &mut crate::runtime::engine::engine_access::EngineMut<'_>,
            serde_json::Value,
        ) -> JsonRpcResponse,
    {
        let take = |resp: JsonRpcResponse, out: &mut Vec<Vec<serde_json::Value>>| {
            let result = resp.result;
            for (i, slot) in out.iter_mut().enumerate() {
                let arr = match fields.get(i) {
                    Some(k) => result.as_ref().and_then(|v| v.get(k)),
                    None => result.as_ref(),
                }
                .and_then(|v| v.as_array());
                if let Some(arr) = arr {
                    slot.extend(arr.iter().cloned());
                }
            }
        };
        // pty.list는 종료한 PTY도 정리하므로 engine을 가변으로 빌린다.
        // 창과 parked engine을 한 번씩 방문하므로 같은 자원이 두 번 합산되지 않는다.
        let core = &mut self.services;
        let mut combined: Vec<Vec<serde_json::Value>> = vec![Vec::new(); fields.len().max(1)];
        for (s, mut e) in engines_mut!(self).sessions() {
            take(f(core, s, &mut e, id.clone()), &mut combined);
        }
        combined
    }
}

fn one(mut buckets: Vec<Vec<serde_json::Value>>) -> Vec<serde_json::Value> {
    buckets.pop().unwrap_or_default()
}

/// normal의 workspace 수는 합하고 모든 engine에서 접혔을 때만 collapsed를 true로 둔다.
/// 다른 행의 index는 각 engine 안의 위치라 합친 결과에서 중복될 수 있다.
fn fold_normal(rows: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let mut count: u64 = 0;
    let mut collapsed = true;
    let mut seen_normal = false;
    let mut rest: Vec<serde_json::Value> = Vec::new();
    let mut name = "normal".to_string();
    for row in rows {
        if row.get("is_normal").and_then(|v| v.as_bool()) != Some(true) {
            rest.push(row);
            continue;
        }
        seen_normal = true;
        count += row
            .get("workspace_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        collapsed &= row
            .get("collapsed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if let Some(n) = row.get("name").and_then(|v| v.as_str()) {
            name = n.to_string();
        }
    }
    if !seen_normal {
        return rest;
    }
    let mut out = Vec::with_capacity(rest.len() + 1);
    out.push(json!({
        "id": 0,
        "name": name,
        "index": 0,
        "collapsed": collapsed,
        "is_normal": true,
        "workspace_count": count,
    }));
    out.extend(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::fold_normal;
    use serde_json::json;

    fn cat(id: u32, is_normal: bool, count: u64, collapsed: bool) -> serde_json::Value {
        json!({
            "id": id,
            "name": if is_normal { "normal" } else { "work" },
            "index": 0,
            "collapsed": collapsed,
            "is_normal": is_normal,
            "workspace_count": count,
        })
    }

    #[test]
    fn normal_folds_into_one_row_carrying_the_summed_count() {
        let rows = vec![
            cat(0, true, 2, false),
            cat(1, false, 1, false),
            cat(0, true, 3, false),
            cat(2, false, 0, false),
        ];
        let out = fold_normal(rows);
        assert_eq!(
            out.len(),
            3,
            "normal 항목이 하나로 합쳐지지 않았다: {out:?}"
        );
        assert_eq!(out[0]["is_normal"], json!(true), "normal 이 맨 앞이 아니다");
        assert_eq!(out[0]["workspace_count"], json!(5));
        assert_eq!(out[0]["index"], json!(0));
        let ids: Vec<u64> = out.iter().map(|r| r["id"].as_u64().expect("id")).collect();
        assert_eq!(ids, vec![0, 1, 2]);
    }

    #[test]
    fn collapsed_is_true_only_when_every_window_has_it_collapsed() {
        assert_eq!(
            fold_normal(vec![cat(0, true, 0, true), cat(0, true, 0, true)])[0]["collapsed"],
            json!(true)
        );
        assert_eq!(
            fold_normal(vec![cat(0, true, 0, true), cat(0, true, 0, false)])[0]["collapsed"],
            json!(false),
            "한 창이라도 펼쳐져 있으면 접혔다고 답하면 안 된다"
        );
    }

    #[test]
    fn no_normal_row_is_invented_when_none_was_listed() {
        assert!(fold_normal(vec![]).is_empty());
        let only_other = fold_normal(vec![cat(1, false, 1, false)]);
        assert_eq!(only_other.len(), 1);
        assert_eq!(only_other[0]["id"], json!(1));
    }
}
