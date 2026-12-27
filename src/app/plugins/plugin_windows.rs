//! Runtime declarations and modeless, non-restored plugin windows.
//! Only an actual tool selection or a live input callback may activate a window.
use super::super::{App, event::WindowRequestOrigin};
use serde_json::{Value, json};
use std::collections::HashMap;
use tasty_host_plugin::manager::PendingPluginCall;
use tasty_plugin_protocol::window::{Declaration, Owner};
use winit::{
    event_loop::ActiveEventLoop,
    window::{WindowAttributes, WindowId},
};

type Key = (String, String);

/// 플러그인이 선언한 창. 창 스레드가 멈춘 동안에는 세션 스레드가 넘겨받아 선언을 적고 지운다.
#[derive(Default)]
pub(in super::super) struct Declarations(HashMap<Key, (Declaration, PendingPluginCall)>);

impl Declarations {
    /// `window.declare` 하나를 검사해 적는다. 창을 만들거나 찾지 않는다.
    pub(in super::super) fn declare(
        &mut self,
        manager: Option<&crate::plugin::PluginManager>,
        call: &PendingPluginCall,
    ) -> Result<(), String> {
        let key = declared_key(call)?;
        let decl: Declaration =
            serde_json::from_value(call.params.clone()).map_err(|e| e.to_string())?;
        decl.validate()?;
        if !manager.is_some_and(|mgr| {
            mgr.packages().iter().any(|p| {
                p.manifest.id == call.plugin_id
                    && p.manifest.surface_kinds.iter().any(|k| k.kind == decl.kind)
            })
        }) {
            return Err("plugin does not declare this surface kind".into());
        }
        let mut binding = call.clone();
        binding.params = Value::Null;
        self.0.insert(key, (decl, binding));
        Ok(())
    }

    /// `window.undeclare` 하나를 처리한다. 이미 열린 창은 닫지 않는다.
    pub(in super::super) fn undeclare(&mut self, call: &PendingPluginCall) -> Result<(), String> {
        self.0.remove(&declared_key(call)?);
        Ok(())
    }
}

fn declared_key(call: &PendingPluginCall) -> Result<Key, String> {
    let id = call.params["id"].as_str().ok_or("missing window id")?;
    Ok((call.plugin_id.clone(), id.to_owned()))
}

#[derive(Clone)]
pub(in super::super) struct Request {
    key: Key,
    pub(in super::super) decl: Declaration,
    pub(in super::super) params: Value,
    owner: Option<WindowId>,
    user: bool,
    reply: Option<PendingPluginCall>,
}
impl Request {
    pub(in super::super) fn attributes(&self, mut attrs: WindowAttributes) -> WindowAttributes {
        if let Some([w, h]) = self.decl.default_size {
            attrs = attrs.with_inner_size(winit::dpi::LogicalSize::new(w, h));
        }
        if let Some([w, h]) = self.decl.min_size {
            attrs = attrs.with_min_inner_size(winit::dpi::LogicalSize::new(w, h));
        }
        attrs
            .with_resizable(self.decl.resizable)
            .with_title(crate::adapters::ui::label_or_raw_key(
                &self.decl.title_i18n_key,
            ))
    }
}

#[derive(Default)]
pub(in super::super) struct Book {
    pub(in super::super) declarations: Declarations,
    queued: HashMap<u64, Request>,
    open: HashMap<WindowId, (Key, Option<WindowId>)>,
    pub(in super::super) creating: Option<Request>,
    pub(in super::super) cancelled: Option<WindowId>,
}
impl Book {
    pub(in super::super) fn contains(&self, id: WindowId) -> bool {
        self.open.contains_key(&id)
    }

    /// 열린 플러그인 창 `id`를 연 플러그인과 선언한 창 이름.
    pub(in super::super) fn key_of(&self, id: WindowId) -> Option<&(String, String)> {
        self.open.get(&id).map(|(key, _)| key)
    }

    /// `owner`가 주인인 열린 플러그인 창.
    pub(in super::super) fn owned_by(
        &self,
        owner: WindowId,
    ) -> impl Iterator<Item = WindowId> + '_ {
        self.open
            .iter()
            .filter_map(move |(&child, (_, of))| (*of == Some(owner)).then_some(child))
    }

    /// 열린 창 `child`를 `owner`가 주인인 플러그인 창으로 적는다.
    // 쓰는 시험(window_access_role_tests)이 Linux에서만 컴파일된다.
    #[cfg(all(test, target_os = "linux"))]
    pub(in super::super) fn own_for_test(&mut self, child: WindowId, owner: Option<WindowId>) {
        self.own_by_plugin_for_test(child, "com.example.viewer", owner);
    }

    /// 열린 창 `child`를 `plugin`이 연 창으로 적는다.
    #[cfg(all(test, target_os = "linux"))]
    pub(in super::super) fn own_by_plugin_for_test(
        &mut self,
        child: WindowId,
        plugin: &str,
        owner: Option<WindowId>,
    ) {
        let key = (plugin.to_owned(), "document".to_owned());
        self.open.insert(child, (key, owner));
    }
}

#[cfg(all(test, target_os = "linux"))]
impl App {
    /// 선언된 창을 여는 호출 하나를 제품 경로로 대기열에 넣는다. 창은 뒤에 오는 이벤트가 연다.
    pub(in super::super) fn queue_plugin_window_for_test(&mut self, call: PendingPluginCall) {
        let key = (call.plugin_id.clone(), "document".to_owned());
        let decl = Declaration {
            id: key.1.clone(),
            kind: "empty".into(),
            title_i18n_key: "viewer.document".into(),
            default_size: None,
            min_size: None,
            resizable: true,
            multi_instance: true,
            owner: Owner::None,
        };
        self.plugin_windows
            .declarations
            .0
            .insert(key.clone(), (decl, call.clone()));
        self.queue_plugin_window(key, json!({}), None, false, Some(call))
            .expect("the declared window is queued");
    }

    /// 첫 surface 준비가 성공하는 플러그인 창을 만들기 시작한다. `empty`는 플러그인 없이도 등록된 종류다.
    pub(in super::super) fn begin_plugin_window_for_test(
        &mut self,
        event_loop: &ActiveEventLoop,
        owner: Option<WindowId>,
    ) -> WindowId {
        self.begin_plugin_window_of_kind_for_test(event_loop, "empty", owner)
    }

    /// 첫 surface가 `kind`이고 `owner`가 주인인 플러그인 창을 실제 생성 경로로 만들기 시작한다. 창은 만드는 중인
    /// 상태로 남는다. 등록되지 않은 `kind`를 주면 첫 surface 준비가 실패한다.
    pub(in super::super) fn begin_plugin_window_of_kind_for_test(
        &mut self,
        event_loop: &ActiveEventLoop,
        kind: &str,
        owner: Option<WindowId>,
    ) -> WindowId {
        let decl = Declaration {
            id: "document".into(),
            kind: kind.into(),
            title_i18n_key: "viewer.document".into(),
            default_size: Some([128, 128]),
            min_size: None,
            resizable: true,
            multi_instance: true,
            owner: owner.map_or(Owner::None, |_| Owner::Window),
        };
        self.plugin_windows.creating = Some(Request {
            key: ("com.example.viewer".into(), "document".into()),
            decl,
            params: json!({}),
            owner,
            user: false,
            reply: None,
        });
        let id = self
            .create_new_window(event_loop, WindowRequestOrigin::Agent)
            .expect("a window being created");
        self.plugin_windows.creating = None;
        self.plugin_windows.own_for_test(id, owner);
        id
    }

    /// 대기열의 창 요청을 이벤트 루프가 `AppEvent::PluginWindow`를 받았을 때처럼 처리한다.
    pub(in super::super) fn open_queued_plugin_windows_for_test(
        &mut self,
        event_loop: &ActiveEventLoop,
    ) {
        let queued: Vec<_> = self.plugin_windows.queued.keys().copied().collect();
        for id in queued {
            self.open_plugin_window(event_loop, id);
        }
    }
}

impl App {
    fn reply_window(&mut self, call: Option<&PendingPluginCall>, result: Result<Value, String>) {
        if let (Some(call), Some(mgr)) = (call, self.plugin_manager.as_mut())
            && mgr.plugin_call_is_current(call)
        {
            match result {
                Ok(value) => mgr.send_plugin_call_result(call, Some(value), None, None),
                Err(msg) => mgr.send_plugin_call_result(call, None, Some(msg), Some(-32602)),
            }
        }
    }

    pub(crate) fn plugin_window_request(&mut self, call: PendingPluginCall) {
        let result = self.route_plugin_window(&call);
        if let Some(result) = result.transpose() {
            self.reply_window(Some(&call), result);
        }
    }
    fn route_plugin_window(&mut self, call: &PendingPluginCall) -> Result<Option<Value>, String> {
        let key = declared_key(call)?;
        match call.method.as_str() {
            "window.declare" => self
                .plugin_windows
                .declarations
                .declare(self.plugin_manager.as_ref(), call)?,
            "window.undeclare" => self.plugin_windows.declarations.undeclare(call)?,
            "window.open" => {
                let origin = call.params.get("origin_request_id").and_then(Value::as_u64);
                let user = self
                    .plugin_manager
                    .as_ref()
                    .is_some_and(|mgr| mgr.has_banner_input(&call.plugin_id, origin));
                let source = match self
                    .plugin_manager
                    .as_ref()
                    .and_then(|mgr| mgr.active_command_surface(&call.plugin_id, origin))
                {
                    Some(sid) => self.find_main_with_surface(sid),
                    None => self.view.focused_view_id,
                };
                let params = call
                    .params
                    .get("params")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if !params.is_object() {
                    return Err("expected surface parameters".into());
                }
                self.queue_plugin_window(key, params, source, user, Some(call.clone()))?;
                return Ok(None);
            }
            _ => return Err("invalid method".into()),
        }
        Ok(Some(json!({})))
    }

    pub(crate) fn drain_plugin_window_tools(&mut self) {
        let mut commands = Vec::new();
        for (id, view) in &mut self.view.views {
            if let Some(main) = view.as_main_mut() {
                commands.extend(
                    main.state
                        .dialogs
                        .plugin_window_requests
                        .drain(..)
                        .map(|c| (*id, c)),
                );
            }
        }
        for (source, (plugin, id, user)) in commands {
            if let Err(error) =
                self.queue_plugin_window((plugin, id), json!({}), Some(source), user, None)
            {
                tracing::warn!(%error,"plugin window tool unavailable");
            }
        }
    }

    fn queue_plugin_window(
        &mut self,
        key: Key,
        params: Value,
        source: Option<WindowId>,
        user: bool,
        reply: Option<PendingPluginCall>,
    ) -> Result<(), String> {
        let (decl, binding) = self
            .plugin_windows
            .declarations
            .0
            .get(&key)
            .ok_or("window not declared")?;
        if !self
            .plugin_manager
            .as_ref()
            .is_some_and(|mgr| mgr.plugin_call_is_current(binding))
        {
            return Err("window declaration expired".into());
        }
        let owner = if decl.owner == Owner::Window {
            Some(source.ok_or("missing owner window")?)
        } else {
            None
        };
        if self.plugin_windows.queued.len() >= 32 {
            return Err("too many window requests".into());
        }
        let request = Request {
            key,
            decl: decl.clone(),
            params,
            owner,
            user,
            reply,
        };
        let id = rand::random();
        self.plugin_windows.queued.insert(id, request);
        crate::shortcuts::send_app_event(&self.view.proxy, crate::AppEvent::PluginWindow(id));
        Ok(())
    }

    /// 저널이 중단됐거나 이벤트를 보류할 자리가 없어 열지 않는 창. 대기열에서 빼고, 창을 요청한 플러그인
    /// 호출이 있으면 거절한다.
    pub(in super::super) fn refuse_queued_plugin_window(
        &mut self,
        id: u64,
        code: i32,
        refusal: String,
    ) {
        if let Some(call) = self
            .plugin_windows
            .queued
            .remove(&id)
            .and_then(|request| request.reply)
            && let Some(manager) = self.plugin_manager.as_mut()
        {
            manager.send_plugin_call_result(&call, None, Some(refusal), Some(code));
        }
    }

    pub(crate) fn open_plugin_window(&mut self, event_loop: &ActiveEventLoop, id: u64) {
        let Some(request) = self.plugin_windows.queued.remove(&id) else {
            return;
        };
        let result = self.start_plugin_window(event_loop, &request);
        self.reply_window(
            request.reply.as_ref(),
            result.map(|wid| json!({"window_id":u64::from(wid)})),
        );
    }
    fn start_plugin_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        request: &Request,
    ) -> Result<WindowId, String> {
        let valid = self
            .plugin_windows
            .declarations
            .0
            .get(&request.key)
            .is_some_and(|(current, binding)| {
                *current == request.decl
                    && self
                        .plugin_manager
                        .as_ref()
                        .is_some_and(|mgr| mgr.plugin_call_is_current(binding))
            });
        let owned = self.engines().windows().any(|(_, engine)| {
            engine
                .runtime
                .surface_registry
                .get_live(&request.decl.kind)
                .is_some_and(|def| def.source.plugin_id() == Some(request.key.0.as_str()))
        });
        if !valid
            || !owned
            || request
                .owner
                .is_some_and(|w| !self.view.views.contains_key(&w))
        {
            return Err("window source disappeared".into());
        }
        if !request.decl.multi_instance
            && let Some((&wid, _)) = self
                .plugin_windows
                .open
                .iter()
                .find(|(_, entry)| entry.0 == request.key)
        {
            if request.user
                && let Some(main) = self.view.views.get(&wid).and_then(|v| v.as_main())
            {
                main.base.winit.set_minimized(false);
                main.base.winit.focus_window();
            }
            return Ok(wid);
        }
        // `tab.create`와 같이 없는 폴더는 거절한다. 열린 창을 돌려줄 때는 cwd를 쓰지 않으므로 보지 않는다.
        use crate::app::journal::commands::create_spec::{explicit_cwd, refuse_missing_cwd};
        refuse_missing_cwd(explicit_cwd(&request.params).as_deref())?;
        self.plugin_windows.creating = Some(request.clone());
        let origin = if request.user {
            WindowRequestOrigin::User
        } else {
            WindowRequestOrigin::Agent
        };
        let created = self.create_new_window(event_loop, origin);
        self.plugin_windows.creating = None;
        let wid = created?;
        self.plugin_windows
            .open
            .insert(wid, (request.key.clone(), request.owner));
        Ok(wid)
    }

    fn close_or_cancel_plugin(
        &mut self,
        id: WindowId,
        reason: tasty_plugin_protocol::LifecycleReason,
    ) {
        if self
            .pending_window
            .as_ref()
            .is_some_and(|p| p.window.id() == id)
        {
            self.plugin_windows.cancelled = Some(id);
            // `window.open`이 이미 이 ID로 성공을 답했으므로 화면에 나오지 않은 창도 닫힘을 알린다. 여기서 등록을
            // 지우므로 뒤이은 정리나 만들기 실패는 다시 알리지 않는다.
            if self.plugin_windows.open.remove(&id).is_some() {
                self.emit_cancelled_window_closed(id, reason);
            }
        } else {
            self.close_main_window(id, reason);
        }
    }
    /// 만들기를 취소한 창의 `window.closed`. 창이 만들어졌다는 통지가 나간 적이 없으므로 그와 짝인 Lua 훅은 부르지 않는다.
    fn emit_cancelled_window_closed(
        &mut self,
        id: WindowId,
        reason: tasty_plugin_protocol::LifecycleReason,
    ) {
        if let Some(mgr) = self.plugin_manager.as_mut() {
            let payload = tasty_plugin_protocol::events::payloads::WindowClosed {
                window_id: u64::from(id),
                reason,
            };
            mgr.emit_host_event(
                "window.closed",
                &payload,
                tasty_plugin_protocol::EventScope::System,
            );
        }
    }
    /// 만들기에 실패한 대기 창의 등록을 지운다. `window.open`이 이미 이 ID로 성공을 답했으므로 닫힘을 한 번 알린다.
    /// 취소한 창은 취소할 때 등록을 지우고 알렸으므로 다시 알리지 않는다.
    pub(in super::super) fn fail_pending_plugin_window(&mut self, id: WindowId) {
        let announced = self.plugin_windows.open.contains_key(&id);
        self.forget_pending_plugin_window(id);
        if announced {
            self.emit_cancelled_window_closed(id, tasty_plugin_protocol::LifecycleReason::Crash);
        }
    }
    pub(in super::super) fn forget_pending_plugin_window(&mut self, id: WindowId) {
        self.plugin_windows.open.remove(&id);
        if self.plugin_windows.cancelled == Some(id) {
            self.plugin_windows.cancelled = None;
        }
    }
    pub(crate) fn plugin_window_closed(&mut self, id: WindowId) {
        self.plugin_windows.open.remove(&id);

        let children: Vec<_> = self.plugin_windows.owned_by(id).collect();
        for wid in children {
            self.close_or_cancel_plugin(wid, tasty_plugin_protocol::LifecycleReason::OwnerClosed);
        }
    }
    /// 모든 창을 park하기 전에 플러그인 창을 닫는다. 만드는 중인 창은 취소한다. 주인이 있는 창의 사유는 주인 창이
    /// 없어질 때와 같은 `owner_closed`, 주인이 없는 창은 최소화한 사용자의 `user`나 GPU 오류의 `crash`다. 플러그인 창에 연결된 디스플레이
    /// 창은 연결만 풀어 다른 창과 함께 park되게 한다. 연결을 둔 채 닫으면 실행 중인 터미널까지 함께 끝난다.
    pub(in super::super) fn close_plugin_windows_before_parking(&mut self) {
        use tasty_plugin_protocol::LifecycleReason;
        let unowned = if self.shared_gpu.device.fault().is_some() {
            LifecycleReason::Crash
        } else {
            LifecycleReason::User
        };
        let windows: Vec<_> = self
            .plugin_windows
            .open
            .iter()
            .map(|(&id, (_, owner))| (id, owner.is_some()))
            .collect();
        for (id, _) in &windows {
            self.unlink_displays(*id);
        }
        for (id, owned) in windows {
            // 주인이 먼저 닫히며 함께 닫힌 창은 다시 닫지 않는다.
            if !self.plugin_windows.contains(id) {
                continue;
            }
            let reason = if owned {
                LifecycleReason::OwnerClosed
            } else {
                unowned
            };
            self.close_or_cancel_plugin(id, reason);
        }
    }
    pub(crate) fn close_plugin_windows(&mut self, plugin: &str) {
        self.plugin_windows
            .declarations
            .0
            .retain(|key, _| key.0 != plugin);
        self.plugin_windows.queued.retain(|_, r| r.key.0 != plugin);
        let ids: Vec<_> = self
            .plugin_windows
            .open
            .iter()
            .filter_map(|(&wid, (key, _))| (key.0 == plugin).then_some(wid))
            .collect();
        for id in ids {
            self.close_or_cancel_plugin(id, tasty_plugin_protocol::LifecycleReason::PluginStopped);
        }
    }
}
