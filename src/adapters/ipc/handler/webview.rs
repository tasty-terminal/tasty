//! 플러그인이 RemoteSurface에 URL·실행 중 배율을 설정하면 sync_webviews가 native WebView에 반영한다.

pub(crate) mod script;

use super::pipeline::params::require_u32;
use serde_json::Value;

use tasty_ipc::protocol::JsonRpcResponse;

/// 문서 변경을 attach 클라이언트에 알린다. 대상과 허용 종류는 attach_runtime이 검사한다.
#[cfg(feature = "gui")]
fn notify_content_changed(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    surface: &crate::plugin_bridge::remote_surface::RemoteSurface,
    sid: u32,
) {
    crate::remote::server::notify_markdown_changed(
        &engine.live.occupancy,
        engine.remote,
        surface.capabilities,
        sid,
    );
}

/// RemoteSurface에 URL과 페이지 작성자 정보를 기록한다.
/// 외부 호출도 URL을 설정할 수 있지만 소유 플러그인이 쓴 페이지의 클릭만
/// 파일 열기의 사용자 행동으로 인정한다(docs/features/file-handler/index.md).
pub fn handle_set_url(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    caller: &tasty_ipc::caller::CallerContext,
    id: Value,
    params: &Value,
) -> JsonRpcResponse {
    let sid = match require_u32(params, "surface_id", &id) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let url = match params.get("url").and_then(|v| v.as_str()) {
        Some(u) => u.to_string(),
        None => return JsonRpcResponse::invalid_params(id, "missing 'url'"),
    };
    // 선택 인자. host chrome은 url 대신 이 이름을 보인다(raw HTML url의 원문 노출 방지).
    let label = params
        .get("label")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    // 선택 인자. 명시적 새로고침의 요청이면 true다. 지금 실린 본문과 같으면 GUI 동기화가 native WebView를
    // 새로 만든다(docs/reference/api.md).
    let explicit_reload = match params.get(tasty_ipc::webview_reload::PARAM_EXPLICIT_RELOAD) {
        None | Some(Value::Null) => false,
        Some(value) => match value.as_bool() {
            Some(flag) => flag,
            None => {
                return JsonRpcResponse::invalid_params(id, "'explicit_reload' must be a boolean");
            }
        },
    };

    // 분할 탭의 비포커스 surface도 찾도록 레이아웃 전체를 순회한다.
    for ws in &engine.workspaces() {
        for &pid in &ws.pane_layout().all_pane_ids() {
            if let Some(pane) = ws.pane_layout().find_pane(pid) {
                for tab in &pane.tabs {
                    let Some(layout) = tab.layout_if_initialized() else {
                        continue;
                    };
                    let Some(surface) = layout
                        .find_surface(sid)
                        .and_then(|_| engine.find_surface_by_id(sid))
                    else {
                        continue;
                    };
                    if let Some(rs) = surface
                        .as_any()
                        .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>(
                    ) {
                        let owner = is_owner(caller, rs);
                        rs.set_webview_request(Some(url), label, owner, explicit_reload);
                        #[cfg(feature = "gui")]
                        notify_content_changed(engine, rs, sid);
                        let reply = if owner && cfg!(feature = "gui") {
                            serde_json::json!({"ok":true, "surface_shown":true})
                        } else {
                            serde_json::json!({"ok":true})
                        };
                        return JsonRpcResponse::success(id, reply);
                    }
                    tracing::warn!(
                        "webview.set_url: surface {sid} is not a webview-enabled RemoteSurface"
                    );
                    return JsonRpcResponse::error(
                        id,
                        -32000,
                        "surface is not a webview-enabled RemoteSurface",
                    );
                }
            }
        }
    }
    tracing::warn!("webview.set_url: surface {sid} not found in any workspace layout");
    JsonRpcResponse::error(id, -32000, "surface_id not found")
}

fn is_owner(
    caller: &tasty_ipc::caller::CallerContext,
    rs: &crate::plugin_bridge::remote_surface::RemoteSurface,
) -> bool {
    matches!(
        caller,
        tasty_ipc::caller::CallerContext::Plugin { plugin_id, .. } if *plugin_id == rs.plugin_id
    )
}

/// `webview.set_zoom` 이 기록한 값. `changed` 는 기록 전 값과 달랐는지다(다시 그릴 창을 고를 때 쓴다).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ZoomRecord {
    pub(crate) zoom: Option<f64>,
    pub(crate) changed: bool,
}

/// `webview.set_zoom` 거절. JSON-RPC 오류 코드와 문구다.
pub(crate) type ZoomRejection = (i32, String);

/// `webview.set_zoom` 인자. `zoom` 은 생략할 수 없고 `null` 이면 플러그인 값을 놓는다.
pub(crate) fn parse_set_zoom(params: &Value) -> Result<(u32, Option<f64>), ZoomRejection> {
    let invalid = |m: &str| (-32602, format!("webview.set_zoom: {m}"));
    let sid = super::pipeline::params::read_u32(params, "surface_id")
        .map_err(|m| invalid(&m))?
        .ok_or_else(|| invalid("missing 'surface_id'"))?;
    if params.get("zoom").is_none() {
        return Err(invalid("missing 'zoom'"));
    }
    // `null` 은 읽기 결과가 `None` 이라 플러그인 값을 놓는다.
    let zoom = super::pipeline::params::read_f64(params, "zoom")
        .map_err(|m| invalid(&m))?
        .filter(|z| z.is_finite())
        .map(|z| {
            z.clamp(
                tasty_plugin_manifest::WEBVIEW_ZOOM_MIN,
                tasty_plugin_manifest::WEBVIEW_ZOOM_MAX,
            )
        });
    Ok((sid, zoom))
}

/// 플러그인이 자기 WebView surface 의 실행 중 배율을 정한다. 설정 값은 바꾸지 않고 그 surface 객체에만 기록한다.
/// 창을 모르는 공용 함수라 GUI·헤드리스 플러그인 호출 진입부가 함께 부른다. surface 가 이 engine 에 없으면 `None` 이다.
/// 대상 kind 가 지금 등록된 정의에서 WebView 렌더링이 아니거나 호출 플러그인이 소유자가 아니면 거절한다.
pub(crate) fn set_plugin_zoom(
    engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    plugin_id: &str,
    sid: u32,
    zoom: Option<f64>,
) -> Option<Result<ZoomRecord, ZoomRejection>> {
    let surface = engine.find_surface_by_id(sid)?;
    let reject = |m: String| Some(Err((-32000, format!("webview.set_zoom: {m}"))));
    let webview = engine
        .runtime
        .surface_registry
        .get_live(surface.kind())
        .is_some_and(|def| {
            def.rendering
                == crate::runtime::surfaces::surface_registry::RegisteredRendering::Webview
        });
    let remote = surface
        .as_any()
        .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>();
    let Some(remote) = remote.filter(|_| webview) else {
        return reject(format!("surface {sid} is not a plugin WebView surface"));
    };
    if remote.plugin_id != plugin_id {
        return reject(format!(
            "plugin '{plugin_id}' does not own surface {sid} (owner '{}')",
            remote.plugin_id
        ));
    }
    let changed = remote.set_plugin_zoom(zoom);
    Some(Ok(ZoomRecord { zoom, changed }))
}

/// 어느 engine 에도 대상 surface 가 없을 때의 거절.
pub(crate) fn zoom_target_missing(sid: u32) -> ZoomRejection {
    (-32000, format!("webview.set_zoom: surface {sid} not found"))
}

/// 플러그인 호출 응답으로 보낼 결과·오류·코드. 응답은 기록한 요청값이다(적용 결과가 아니다).
pub(crate) fn zoom_call_result(
    outcome: &Result<ZoomRecord, ZoomRejection>,
) -> (Option<Value>, Option<String>, Option<i32>) {
    match outcome {
        Ok(record) => (Some(serde_json::json!({ "zoom": record.zoom })), None, None),
        Err((code, message)) => (None, Some(message.clone()), Some(*code)),
    }
}

#[cfg(all(test, feature = "gui"))]
mod tests {
    use super::*;
    use serde_json::json;
    use tasty_model::SplitDirection;

    pub(super) fn fixture(
        markdown_count: u32,
        sole_markdown: bool,
    ) -> (
        crate::state::RequestContext,
        crate::runtime::engine::engine_session::EngineSession,
    ) {
        use tasty_core::{DomainEvent as E, Placement, Ratio, SplitSpec, SurfaceSpec};
        let mut events = vec![
            E::CategoryCreated {
                id: 0,
                name: "normal".into(),
                index: 0,
            },
            E::WorkspaceCreated {
                id: 1,
                name: "workspace".into(),
                category: 0,
                index: 0,
                pane: 1,
            },
            E::TabCreated {
                id: 1,
                pane: 1,
                index: 0,
                name: "tab".into(),
                surface: SurfaceSpec {
                    id: 1,
                    kind: if sole_markdown {
                        "markdown"
                    } else {
                        "terminal"
                    }
                    .into(),
                    data: None,
                },
            },
        ];
        for index in 0..markdown_count {
            events.push(E::SurfaceSplit {
                target: 1,
                surface: SurfaceSpec {
                    id: index + 2,
                    kind: "markdown".into(),
                    data: None,
                },
                split: SplitSpec {
                    direction: SplitDirection::Vertical,
                    ratio: Ratio::from_f32(0.5),
                    placement: Placement::After,
                },
            });
        }
        let (state, mut owner) =
            crate::state::tests::test_state_from_model(crate::state::tests::test_model(events));
        let ids: Vec<u32> = if sole_markdown {
            vec![1]
        } else {
            (2..markdown_count + 2).collect()
        };
        for sid in ids {
            owner.install_surface_object(
                sid,
                Box::new(
                    crate::plugin_bridge::remote_surface::RemoteSurface::new(
                        sid,
                        "markdown",
                        "com.tasty.markdown".into(),
                        "markdown".into(),
                    )
                    .with_capabilities(
                        crate::runtime::surfaces::surface_registry::KindCapabilities::fixture(
                            "markdown",
                            "com.tasty.markdown",
                        ),
                    ),
                ),
            );
        }
        (state, owner)
    }

    fn focused_surface_id(
        state: &crate::state::RequestContext,
        engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
    ) -> u32 {
        let ws = engine
            .workspace_at(state.active_workspace_index(engine))
            .expect("workspace index is valid");
        let pane = ws
            .pane_layout()
            .find_pane(state.navigation.pane_id(ws).unwrap())
            .expect("focused pane");
        state
            .navigation
            .surface_id(&pane.tabs[state.navigation.tab_index(pane)])
            .unwrap()
    }

    fn set_url(
        engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
        sid: u32,
    ) -> JsonRpcResponse {
        set_url_as(engine, &tasty_ipc::caller::CallerContext::local(), sid)
    }

    fn set_url_as(
        engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
        caller: &tasty_ipc::caller::CallerContext,
        sid: u32,
    ) -> JsonRpcResponse {
        handle_set_url(
            engine,
            caller,
            json!(1),
            &json!({ "surface_id": sid, "url": "file:///tmp/doc.html" }),
        )
    }

    fn plugin_caller(plugin_id: &str) -> tasty_ipc::caller::CallerContext {
        tasty_ipc::caller::CallerContext::Plugin {
            plugin_id: plugin_id.to_string(),
        }
    }

    pub(super) fn remote_surface<'a>(
        engine: &'a crate::runtime::engine::engine_access::EngineRef<'_>,
        sid: u32,
    ) -> &'a crate::plugin_bridge::remote_surface::RemoteSurface {
        engine
            .surface_object(sid)
            .and_then(|s| {
                s.as_any()
                    .downcast_ref::<crate::plugin_bridge::remote_surface::RemoteSurface>()
            })
            .expect("remote surface")
    }

    #[test]
    fn set_url_remembers_whether_the_owning_plugin_wrote_the_page() {
        let (state, mut engine_session) = fixture(0, true);
        let engine = engine_session.borrow_mut();
        let md_sid = focused_surface_id(&state, &engine.as_ref());
        let owner = remote_surface(&engine.as_ref(), md_sid).plugin_id.clone();
        assert!(!remote_surface(&engine.as_ref(), md_sid).webview_page_by_owner());

        let written_by = |caller: &tasty_ipc::caller::CallerContext| {
            let reply = set_url_as(&engine.as_ref(), caller, md_sid).result.unwrap();
            let owned = remote_surface(&engine.as_ref(), md_sid).webview_page_by_owner();
            assert_eq!(
                reply["surface_shown"] == true,
                owned && cfg!(feature = "gui")
            );
            owned
        };
        assert!(written_by(&plugin_caller(&owner)));
        assert!(!written_by(&tasty_ipc::caller::CallerContext::local()));
        assert!(written_by(&plugin_caller(&owner)));
        assert!(!written_by(&plugin_caller("com.example.other")));
    }

    // 외부 작성자에서 소유 플러그인으로 바뀐 기록은 host가 읽을 때까지 유지한다.
    #[test]
    fn set_url_marks_when_the_owning_plugin_takes_the_page_back() {
        let (state, mut engine_session) = fixture(0, true);
        let engine = engine_session.borrow_mut();
        let md_sid = focused_surface_id(&state, &engine.as_ref());
        let owner = plugin_caller(&remote_surface(&engine.as_ref(), md_sid).plugin_id.clone());
        let agent = tasty_ipc::caller::CallerContext::local();

        let took_over_after = |caller: &tasty_ipc::caller::CallerContext| {
            assert!(set_url_as(&engine.as_ref(), caller, md_sid).error.is_none());
            remote_surface(&engine.as_ref(), md_sid).take_webview_owner_takeover()
        };
        assert!(took_over_after(&owner), "처음 쓴 페이지도 전이다");
        assert!(!took_over_after(&owner));
        assert!(!took_over_after(&agent));
        assert!(took_over_after(&owner));
        assert!(
            !remote_surface(&engine.as_ref(), md_sid).take_webview_owner_takeover(),
            "전이 표시를 가져오면 초기화되어야 한다"
        );
        assert!(!took_over_after(&agent));
        assert!(set_url_as(&engine.as_ref(), &owner, md_sid).error.is_none());
        assert!(set_url_as(&engine.as_ref(), &owner, md_sid).error.is_none());
        assert!(
            remote_surface(&engine.as_ref(), md_sid).take_webview_owner_takeover(),
            "가져가기 전의 전이는 뒤에 쓴 것이 지우지 않는다"
        );
    }

    // label은 URL과 함께 바뀐다. 빼고 보내면 앞 문서의 이름이 남지 않는다.
    #[test]
    fn set_url_stores_the_label_and_clears_it_when_omitted() {
        let (state, mut engine_session) = fixture(0, true);
        let engine = engine_session.borrow_mut();
        let md_sid = focused_surface_id(&state, &engine.as_ref());
        let caller = tasty_ipc::caller::CallerContext::local();
        let send = |params: serde_json::Value| {
            let resp = handle_set_url(&engine.as_ref(), &caller, json!(1), &params);
            assert!(resp.error.is_none(), "{:?}", resp.error);
            remote_surface(&engine.as_ref(), md_sid).webview_label()
        };
        assert_eq!(
            send(json!({ "surface_id": md_sid, "url": "<html></html>", "label": "/docs/a.md" })),
            Some("/docs/a.md".to_string())
        );
        assert_eq!(
            send(json!({ "surface_id": md_sid, "url": "<html></html>" })),
            None
        );
        assert_eq!(
            send(json!({ "surface_id": md_sid, "url": "<html></html>", "label": "" })),
            None
        );
    }

    #[test]
    fn set_url_reaches_non_focused_split_leaf() {
        let (state, mut engine_session) = fixture(1, false);
        let engine = engine_session.borrow_mut();
        let terminal_sid = focused_surface_id(&state, &engine.as_ref());
        let md_sid = 2;

        assert_eq!(focused_surface_id(&state, &engine.as_ref()), terminal_sid);

        let resp = set_url(&engine.as_ref(), md_sid);
        assert!(
            resp.error.is_none(),
            "non-focused split leaf should be reachable: {:?}",
            resp.error
        );
        assert_eq!(resp.result, Some(json!({ "ok": true })));
    }

    #[test]
    fn set_url_reaches_all_leaves_of_nested_split() {
        let (_, mut engine_session) = fixture(2, false);
        let engine = engine_session.borrow_mut();
        // 1차: terminal | markdown_a → 2차: (terminal | markdown_b) | markdown_a
        let md_a = 2;
        let md_b = 3;

        for sid in [md_a, md_b] {
            let resp = set_url(&engine.as_ref(), sid);
            assert!(
                resp.error.is_none(),
                "leaf {sid} should be reachable: {:?}",
                resp.error
            );
        }
    }

    #[test]
    fn set_url_sole_leaf_ok_and_unknown_id_errors() {
        let (state, mut engine_session) = fixture(0, true);
        let engine = engine_session.borrow_mut();
        let md_sid = focused_surface_id(&state, &engine.as_ref());
        let resp = set_url(&engine.as_ref(), md_sid);
        assert!(
            resp.error.is_none(),
            "sole leaf regression: {:?}",
            resp.error
        );

        let resp = set_url(&engine.as_ref(), 999_999);
        assert_eq!(
            resp.error.map(|e| e.message),
            Some("surface_id not found".to_string())
        );
    }

    // 수신자 판정 단독 시험과 별도로 set_url이 실제 변경 통지를 호출하는지 확인한다.
    #[test]
    fn set_url_on_markdown_surface_signals_attached_clients() {
        use tasty_ipc::stream_hub::StreamHub;

        let (state, mut engine_session) = fixture(1, false);
        let engine = engine_session.borrow_mut();
        let terminal_sid = focused_surface_id(&state, &engine.as_ref());
        let md_sid = 2;
        let hub = StreamHub::new();
        let client = hub.alloc_id();
        let rx = hub.register(client);
        engine.remote.set_notifier(hub);
        let ws_id = engine
            .workspace_at(state.active_workspace_index(&engine))
            .expect("workspace index is valid")
            .id;
        engine
            .live
            .occupancy
            .acquire_workspace(ws_id, &[terminal_sid], &[terminal_sid, md_sid], client)
            .expect("acquire workspace");

        for explicit in [false, true] {
            let params =
                json!({ "surface_id": md_sid, "url": "<p>a</p>", "explicit_reload": explicit });
            let resp = handle_set_url(
                &engine.as_ref(),
                &tasty_ipc::caller::CallerContext::local(),
                json!(1),
                &params,
            );
            assert!(resp.error.is_none());
            let frame = rx.try_recv().expect("markdown_changed frame");
            let payload: Value = serde_json::from_slice(&frame.payload).expect("json payload");
            assert_eq!(payload["event"], "markdown_changed", "explicit={explicit}");
        }

        assert!(set_url(&engine.as_ref(), md_sid).error.is_none());
        let frame = rx.try_recv().expect("markdown_changed frame");
        let payload: Value = serde_json::from_slice(&frame.payload).expect("json payload");
        assert_eq!(payload["event"], "markdown_changed");
        assert_eq!(payload["surface_id"], md_sid);
        assert!(rx.try_recv().is_err(), "한 번의 set_url 에 신호는 한 번");

        assert!(set_url(&engine.as_ref(), terminal_sid).error.is_some());
        assert!(
            rx.try_recv().is_err(),
            "webview surface 가 아니면 신호가 없다"
        );
    }

    // explicit_reload 는 생략·null·false 면 일반 요청이고 bool 이 아니면 거절한다. label·작성자·통지는 일반 요청과 같다.
    #[test]
    fn set_url_reads_explicit_reload_as_an_optional_boolean() {
        use tasty_model::Surface as _;
        let (state, mut engine_session) = fixture(0, true);
        let engine = engine_session.borrow_mut();
        let md_sid = focused_surface_id(&state, &engine.as_ref());
        let owner = plugin_caller(&remote_surface(&engine.as_ref(), md_sid).plugin_id.clone());
        let send = |extra: Option<Value>| {
            let mut params = json!({ "surface_id": md_sid, "url": "<p>a</p>", "label": "/a.md" });
            if let Some(value) = extra {
                params["explicit_reload"] = value;
            }
            handle_set_url(&engine.as_ref(), &owner, json!(1), &params)
        };
        let accepted = |resp: JsonRpcResponse| {
            let expected = if cfg!(feature = "gui") {
                json!({"ok":true,"surface_shown":true})
            } else {
                json!({"ok":true})
            };
            assert_eq!(resp.result, Some(expected), "{:?}", resp.error);
            let engine = engine.as_ref();
            let rs = remote_surface(&engine, md_sid);
            assert_eq!(rs.webview_url().as_deref(), Some("<p>a</p>"));
            assert_eq!(rs.webview_label().as_deref(), Some("/a.md"));
            assert!(rs.webview_page_by_owner());
            rs.take_explicit_reload_request()
        };
        assert_eq!(accepted(send(None)), None);
        assert_eq!(accepted(send(Some(Value::Null))), None);
        assert_eq!(accepted(send(Some(json!(false)))), None);
        assert_eq!(
            accepted(send(Some(json!(true)))).as_deref(),
            Some("<p>a</p>")
        );

        for bad in [json!("true"), json!(1), json!({})] {
            let resp = send(Some(bad.clone()));
            assert_eq!(
                resp.error.map(|e| (e.code, e.message)),
                Some((-32602, "'explicit_reload' must be a boolean".to_string())),
                "{bad}"
            );
        }
    }

    #[test]
    fn set_url_on_terminal_leaf_reports_not_webview() {
        let (state, mut engine_session) = fixture(1, false);
        let engine = engine_session.borrow_mut();
        let terminal_sid = focused_surface_id(&state, &engine.as_ref());
        // 분할만 준비한다. 검사 대상은 기존 터미널이며 새 surface ID는 사용하지 않는다.
        let resp = set_url(&engine.as_ref(), terminal_sid);
        assert_eq!(
            resp.error.map(|e| e.message),
            Some("surface is not a webview-enabled RemoteSurface".to_string())
        );
    }

    fn zoom_as(
        engine: &crate::runtime::engine::engine_access::EngineRef<'_>,
        plugin: &str,
        sid: u32,
        zoom: Value,
    ) -> Option<Result<ZoomRecord, ZoomRejection>> {
        let (sid, zoom) =
            parse_set_zoom(&json!({ "surface_id": sid, "zoom": zoom })).expect("valid params");
        set_plugin_zoom(engine, plugin, sid, zoom)
    }

    fn recorded(outcome: Option<Result<ZoomRecord, ZoomRejection>>) -> ZoomRecord {
        outcome.expect("surface found").expect("accepted")
    }

    /// fixture 가 등록한 markdown WebView 설정 출처를 다시 등록한다. fixture 는 등록 뒤 락을 놓으므로, 표를 읽는 시험은
    /// `WEBVIEW_KIND_TEST_LOCK` 을 쥔 뒤 이것을 불러 그 사이 다른 시험이 표를 비웠어도 같은 출처에서 시작한다.
    fn reregister_markdown_source() {
        let decl: tasty_plugin_manifest::SurfaceKindDecl = serde_json::from_value(json!({
            "kind": "markdown",
            "display_name_i18n_key": "surface.kind.markdown",
            "rendering": "webview",
        }))
        .expect("test SurfaceKindDecl");
        crate::runtime::surfaces::surface_registry::webview_kind::register_webview_kind(
            "com.tasty.markdown",
            &decl,
            &[],
        );
    }

    /// 소유 plugin 만 기록하고, 범위를 자르고, `null` 이면 놓는다. 설정 값은 그대로다.
    #[test]
    fn set_zoom_records_the_owner_value_without_touching_settings() {
        use tasty_plugin_manifest::{WEBVIEW_ZOOM_MAX, WEBVIEW_ZOOM_MIN};
        let (state, mut engine_session) = fixture(0, true);
        let engine = engine_session.borrow_mut();
        let sid = focused_surface_id(&state, &engine.as_ref());
        let owner = "com.tasty.markdown";
        let held = |engine: &crate::runtime::engine::engine_access::EngineRef<'_>| {
            remote_surface(engine, sid).plugin_zoom()
        };
        let first = recorded(zoom_as(&engine.as_ref(), owner, sid, json!(130.0)));
        assert_eq!(
            first,
            ZoomRecord {
                zoom: Some(130.0),
                changed: true
            }
        );
        let again = recorded(zoom_as(&engine.as_ref(), owner, sid, json!(130.0)));
        assert!(!again.changed, "같은 값은 바뀐 것이 아니다");
        let high = recorded(zoom_as(&engine.as_ref(), owner, sid, json!(9999)));
        assert_eq!(high.zoom, Some(WEBVIEW_ZOOM_MAX));
        let low = recorded(zoom_as(&engine.as_ref(), owner, sid, json!(-5)));
        assert_eq!(low.zoom, Some(WEBVIEW_ZOOM_MIN));
        let other = zoom_as(&engine.as_ref(), "com.example.other", sid, json!(150.0));
        assert!(matches!(other, Some(Err((-32000, _)))), "{other:?}");
        assert_eq!(
            held(&engine.as_ref()),
            Some(WEBVIEW_ZOOM_MIN),
            "거절은 값을 바꾸지 않는다"
        );
        let released = recorded(zoom_as(&engine.as_ref(), owner, sid, Value::Null));
        assert_eq!(
            released,
            ZoomRecord {
                zoom: None,
                changed: true
            }
        );
        assert_eq!(held(&engine.as_ref()), None);
        assert!(
            engine
                .runtime
                .settings
                .plugin_setting(owner, "zoom")
                .is_none(),
            "실행 중 배율은 설정 값에 쓰지 않는다"
        );
    }

    /// 인자 오류는 -32602, 없는 surface 는 이 engine 의 대상이 아니다(None).
    #[test]
    fn set_zoom_rejects_bad_params_and_misses_unknown_surfaces() {
        for params in [
            json!({ "surface_id": 1 }),
            json!({ "surface_id": 1, "zoom": "big" }),
            json!({ "zoom": 120.0 }),
        ] {
            assert!(
                matches!(parse_set_zoom(&params), Err((-32602, _))),
                "{params}"
            );
        }
        let (_state, mut engine_session) = fixture(0, true);
        let engine = engine_session.borrow_mut();
        assert!(zoom_as(&engine.as_ref(), "com.tasty.markdown", 99, json!(120.0)).is_none());
    }

    /// 판정은 지금 등록된 정의의 렌더링이다. 터미널과, 같은 이름을 일반 remote 로 다시 등록한 kind 는 거절한다.
    /// WebView 등록 때 남은 설정 출처는 판정에 쓰지 않는다.
    #[test]
    fn set_zoom_needs_a_kind_rendered_as_a_webview_now() {
        let (_state, mut engine_session) = fixture(1, false);
        let _lock =
            crate::runtime::surfaces::surface_registry::webview_kind::WEBVIEW_KIND_TEST_LOCK
                .lock()
                .unwrap_or_else(|p| p.into_inner());
        reregister_markdown_source();
        let engine = engine_session.borrow_mut();
        let markdown = 2;
        let terminal = 1;
        let owner = "com.tasty.markdown";
        assert!(matches!(
            zoom_as(&engine.as_ref(), owner, terminal, json!(120.0)),
            Some(Err((-32000, _)))
        ));
        assert!(
            zoom_as(&engine.as_ref(), owner, markdown, json!(120.0))
                .expect("found")
                .is_ok()
        );
        let decl: tasty_plugin_manifest::SurfaceKindDecl = serde_json::from_value(json!({
            "kind": "markdown",
            "display_name_i18n_key": "surface.kind.markdown",
            "rendering": "remote",
        }))
        .expect("test SurfaceKindDecl");
        let (tx, _rx) = std::sync::mpsc::channel();
        crate::plugin_bridge::remote_kind::register_remote_kind(
            &engine.runtime.surface_registry,
            owner,
            &decl,
            tx,
        );
        assert!(
            crate::runtime::surfaces::surface_registry::webview_kind::webview_settings_source(
                "markdown"
            )
            .is_some(),
            "전제: WebView 설정 출처는 남아 있다"
        );
        assert!(matches!(
            zoom_as(&engine.as_ref(), owner, markdown, json!(150.0)),
            Some(Err((-32000, _)))
        ));
    }

    /// 화면에 거는 배율은 plugin 값이 설정 값보다 앞서고, 놓으면 설정 값으로 돌아간다.
    #[test]
    fn resolved_zoom_prefers_the_plugin_value_over_the_setting() {
        let (state, mut engine_session) = fixture(0, true);
        let _lock =
            crate::runtime::surfaces::surface_registry::webview_kind::WEBVIEW_KIND_TEST_LOCK
                .lock()
                .unwrap_or_else(|p| p.into_inner());
        reregister_markdown_source();
        let engine = engine_session.borrow_mut();
        let sid = focused_surface_id(&state, &engine.as_ref());
        let owner = "com.tasty.markdown";
        engine.runtime.settings.set_plugin_setting(
            owner,
            "zoom",
            crate::settings::PluginSettingValue::Number(150.0),
        );
        let resolved = |engine: &crate::runtime::engine::engine_access::EngineRef<'_>| {
            crate::app::webview::webview_sync::resolve_webview_settings(engine, sid).zoom_percent
        };
        assert_eq!(resolved(&engine.as_ref()), 150.0);
        recorded(zoom_as(&engine.as_ref(), owner, sid, json!(120.0)));
        assert_eq!(resolved(&engine.as_ref()), 120.0);
        recorded(zoom_as(&engine.as_ref(), owner, sid, Value::Null));
        assert_eq!(resolved(&engine.as_ref()), 150.0);
    }
}
