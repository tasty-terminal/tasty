//! 원격 File Picker는 열 때부터 원격이다(`mirror_ws_id`). 첫 목록 응답 전의 로딩, 요청 실패·시간 초과에서도
//! 제목 배지와 원격 로딩 문구를 그린다. 호스트 글자는 열 때 위치에서 읽고, 위치가 아직 없으면(동기화 전)
//! 빈 값을 확정하지 않고 다음 프레임에 다시 읽는다.

use crate::adapters::ui::popup::kinds::file_picker::{self, FilePickerOpenedBy, FilePickerOptions};
use crate::adapters::ui::popup::{PopupCx, PopupPayload, PopupScope, defs};
use crate::i18n::t;
use crate::remote::state::MirrorLocation;
use crate::state::{FilePickerLocation, FilePickerRequestId, FpLoadState};

struct Fixture {
    state: crate::state::RequestContext,
    session: crate::runtime::engine::engine_session::EngineSession,
    payload: PopupPayload,
    iid: crate::adapters::ui::popup::PopupInstanceId,
    ws: u32,
}

/// mirror workspace를 원격 위치로 피커를 연다. `location`이 Some이면 열기 전에 그 위치를 게시한다.
fn open_remote(location: Option<MirrorLocation>) -> Fixture {
    crate::i18n::init("en");
    let (mut state, mut session) = crate::state::tests::test_mirror_state();
    for def in defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    let ws = {
        let mut engine = session.borrow_mut();
        let ws = engine.workspace_at(0).expect("mirror workspace").id;
        if let Some(location) = location {
            engine.remote.client.mirror_locations.insert(ws, location);
        }
        let read = engine.read();
        file_picker::open(
            &mut state,
            &read,
            FilePickerRequestId(1),
            FilePickerLocation::Remote {
                mirror_ws_id: ws,
                surface_id: None,
                dir: None,
            },
            FilePickerOptions::default(),
            FilePickerOpenedBy::ToolsMenu,
            PopupScope::Window,
        )
        .expect("picker opens");
        drop(read);
        for intent in state.take_pending_intents() {
            crate::intent::popup::handle(&mut state, &mut engine, &intent);
        }
        ws
    };
    let iid = file_picker::instances::open_pickers(&state)
        .map(|(iid, _)| iid)
        .next()
        .expect("a picker is open");
    let payload = std::mem::replace(
        &mut state.popups.instance_mut(iid).expect("instance").payload,
        PopupPayload::None,
    );
    Fixture {
        state,
        session,
        payload,
        iid,
        ws,
    }
}

impl Fixture {
    fn data(&mut self) -> &mut crate::state::FilePickerData {
        file_picker::instances::picker_of_mut(&mut self.payload).expect("picker payload")
    }

    /// 첫 목록 요청에 원격이 오류로 답한 것을 실제 응답 경로(attach 출력의 list_dir_result)로 반영한다.
    fn answer_the_first_listing_with_an_error(&mut self, reason: &str) {
        let FpLoadState::Loading { request_id, .. } = self.data().load else {
            panic!("the first listing is still pending");
        };
        // 응답은 열린 popup 인스턴스에서 기다리는 피커를 찾으므로 payload 를 되돌려 놓는다.
        let iid = self.iid;
        let payload = std::mem::replace(&mut self.payload, PopupPayload::None);
        self.state
            .popups
            .instance_mut(iid)
            .expect("instance")
            .payload = payload;
        let mut sess = crate::app::attach::attach_client::tests::test_session(
            self.ws,
            std::collections::HashMap::new(),
        );
        {
            let mut engine = self.session.borrow_mut();
            crate::app::attach::attach_client::tests::apply_control_event_in_window(
                &mut sess,
                &mut self.state,
                &mut engine,
                &serde_json::json!({
                    "event": "list_dir_result",
                    "request_id": request_id,
                    "ok": false,
                    "dir": "",
                    "entries": [],
                    "truncated": false,
                    "reason": reason,
                }),
            );
        }
        self.payload = std::mem::replace(
            &mut self
                .state
                .popups
                .instance_mut(iid)
                .expect("instance")
                .payload,
            PopupPayload::None,
        );
    }

    /// 피커를 한 프레임 그리고 칠한 글자들을 돌려준다.
    fn painted(&mut self) -> Vec<String> {
        self.painted_passes().pop().expect("two passes")
    }

    /// 피커를 두 번 그리고(첫 pass 에서 글꼴이 준비된다) pass 마다 칠한 글자들을 돌려준다.
    fn painted_passes(&mut self) -> Vec<Vec<String>> {
        self.shape_passes()
            .into_iter()
            .map(|shapes| {
                shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    })
                    .collect()
            })
            .collect()
    }

    /// 피커를 두 번 그리고 pass 마다 칠한 도형을 돌려준다.
    fn shape_passes(&mut self) -> Vec<Vec<egui::epaint::ClippedShape>> {
        let ctx = tasty_egui_theme::new_context();
        egui_extras::install_image_loaders(&ctx);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        let engine = self.session.borrow_mut();
        let read = engine.read();
        let state = &mut self.state;
        let payload = &mut self.payload;
        let mut out = Vec::new();
        for _ in 0..2 {
            let mut full = ctx.run_pass(raw.clone(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let mut cx = PopupCx {
                            id: file_picker::FILE_PICKER_POPUP_ID,
                            instance: crate::adapters::ui::popup::PopupInstanceId(1),
                            focused: false,
                            keys: crate::adapters::ui::popup::key_input::keys::PopupKeys::new(
                                ui.ctx(),
                                false,
                                crate::adapters::ui::popup::PopupKeyboard::Text,
                                &crate::adapters::ui::input::edit_key::EditBindings::default(),
                            ),
                            payload,
                        };
                        let _action = file_picker::draw_file_picker(
                            ui,
                            |intent| state.dispatch_intent(intent),
                            &read,
                            &mut cx,
                        );
                    })
                });
            });
            full.textures_delta.clear();
            out.push(full.shapes);
        }
        drop(read);
        out
    }
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

/// 첫 목록 응답 전 로딩에서 제목 배지(빈 호스트면 낱말 Remote)와 원격 로딩 문구를 그린다.
#[test]
fn the_first_loading_frame_draws_the_host_badge_and_the_remote_loading_body() {
    let mut f = open_remote(Some(MirrorLocation {
        guess_paths: false,
        host: String::new(),
        stopped: false,
        reconnecting: false,
    }));
    assert!(matches!(f.data().load, FpLoadState::Loading { .. }));
    // 첫 그리기 호출의 출력을 본다(두 번째 pass 만 보면 첫 프레임이 비어도 지나간다).
    let texts = f.painted_passes().swap_remove(0);
    assert!(matches!(f.data().load, FpLoadState::Loading { .. }));
    assert!(has(&texts, t("attach.mirror_pill_label")), "{texts:?}");
    assert!(
        has(&texts, t("filepicker.loading_body_remote")),
        "{texts:?}"
    );
    assert!(
        !has(&texts, t("filepicker.loading_body_local")),
        "{texts:?}"
    );

    let mut f = open_remote(Some(MirrorLocation {
        guess_paths: false,
        host: "work-laptop-attach".into(),
        stopped: false,
        reconnecting: false,
    }));
    let texts = f.painted_passes().swap_remove(0);
    assert!(has(&texts, "work-laptop-attach"), "{texts:?}");
    assert!(
        has(&texts, t("filepicker.loading_body_remote")),
        "{texts:?}"
    );
}

/// 위치가 아직 없을 때(동기화 전) 연 피커는 빈 호스트를 확정하지 않는다. 배지는 낱말 Remote로 그리고,
/// 위치가 게시되면 다음 프레임에 그 호스트로 바뀐다.
#[test]
fn a_picker_opened_before_the_location_sync_picks_up_the_host_later() {
    let mut f = open_remote(None);
    let texts = f.painted();
    assert!(has(&texts, t("attach.mirror_pill_label")), "{texts:?}");
    let ws = f.ws;
    f.session
        .borrow_mut()
        .remote
        .client
        .mirror_locations
        .insert(
            ws,
            MirrorLocation {
                guess_paths: false,
                host: "work-laptop-attach".into(),
                stopped: false,
                reconnecting: false,
            },
        );
    let texts = f.painted();
    assert!(has(&texts, "work-laptop-attach"), "{texts:?}");
    assert!(!has(&texts, t("attach.mirror_pill_label")), "{texts:?}");
}

/// 열린 피커의 배지는 그리는 프레임마다 출처 mirror 의 위치 값을 따른다. 빈 호스트(Some(""))로 연 뒤 이름이
/// 게시되면 이름으로, 이름이 바뀌면 새 이름으로 바뀌고, 위치 값이 빠지면 마지막 값을 둔다. 첫 목록 응답이 채운
/// 값(Some)도 위치 값이 오면 그 값으로 바뀐다.
#[test]
fn an_open_picker_badge_follows_its_mirror_location_every_frame() {
    let set = |f: &mut Fixture, host: Option<&str>| {
        let ws = f.ws;
        let engine = f.session.borrow_mut();
        match host {
            Some(host) => {
                engine.remote.client.mirror_locations.insert(
                    ws,
                    MirrorLocation {
                        guess_paths: false,
                        host: host.into(),
                        stopped: false,
                        reconnecting: false,
                    },
                );
            }
            None => {
                engine.remote.client.mirror_locations.remove(&ws);
            }
        }
    };
    let mut f = open_remote(Some(MirrorLocation {
        guess_paths: false,
        host: String::new(),
        stopped: false,
        reconnecting: false,
    }));
    assert_eq!(f.data().remote_host.as_deref(), Some(""));
    let texts = f.painted();
    assert!(has(&texts, t("attach.mirror_pill_label")), "{texts:?}");

    set(&mut f, Some("work-laptop-attach"));
    let texts = f.painted();
    assert!(has(&texts, "work-laptop-attach"), "{texts:?}");
    assert!(!has(&texts, t("attach.mirror_pill_label")), "{texts:?}");

    set(&mut f, Some("build-eu"));
    let texts = f.painted();
    assert!(has(&texts, "build-eu"), "{texts:?}");
    assert!(!has(&texts, "work-laptop-attach"), "{texts:?}");

    set(&mut f, None);
    let texts = f.painted();
    assert!(has(&texts, "build-eu"), "last seen host: {texts:?}");

    // 첫 목록 응답이 세션 값으로 채운 호스트도 위치 값이 게시되면 그 값으로 바뀐다.
    f.data().remote_host = Some("from-the-listing".into());
    set(&mut f, Some("work-laptop-attach"));
    let texts = f.painted();
    assert!(has(&texts, "work-laptop-attach"), "{texts:?}");
    assert!(!has(&texts, "from-the-listing"), "{texts:?}");
}

/// 응답 대기 시간을 이미 넘긴 조회 시작 시각. Windows의 Instant 기준은 부팅 시각이라 가동 시간보다 긴 값을
/// 빼면 패닉하므로 checked_sub로 빼고, 뺄 수 없으면 시험이 만든 기준 시각에서 그만큼 기다린 뒤 그 기준을 쓴다.
fn timed_out_sent_at() -> std::time::Instant {
    let ago = file_picker::LIST_DIR_SOFT_TIMEOUT + std::time::Duration::from_secs(1);
    std::time::Instant::now()
        .checked_sub(ago)
        .unwrap_or_else(|| {
            let base = std::time::Instant::now();
            tasty_utils::time::sleep(ago);
            base
        })
}

/// 첫 조회가 끊기거나(오류 응답) 시간을 넘겨도 배지는 남는다.
#[test]
fn the_host_badge_stays_when_the_first_listing_fails_or_times_out() {
    for timed_out in [false, true] {
        let mut f = open_remote(Some(MirrorLocation {
            guess_paths: false,
            host: "work-laptop-attach".into(),
            stopped: false,
            reconnecting: false,
        }));
        if timed_out {
            f.data().load = FpLoadState::Loading {
                request_id: 1,
                sent_at: timed_out_sent_at(),
            };
        } else {
            f.answer_the_first_listing_with_an_error("connection reset by peer");
            assert!(
                matches!(&f.data().load, FpLoadState::ErrorConn(reason) if reason == "connection reset by peer"),
                "{:?}",
                f.data().load
            );
        }
        let texts = f.painted();
        assert!(
            matches!(f.data().load, FpLoadState::ErrorConn(_)),
            "timed_out={timed_out}"
        );
        assert!(
            has(&texts, "work-laptop-attach"),
            "timed_out={timed_out}: {texts:?}"
        );
        assert!(
            has(&texts, t("filepicker.error_conn.title")),
            "timed_out={timed_out}: {texts:?}"
        );
    }
}

/// 글리프 이미지(텍스처 사각형)의 (사각형, tint).
fn glyphs(shapes: &[egui::epaint::ClippedShape]) -> Vec<(egui::Rect, egui::Color32)> {
    shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.brush.is_some() => Some((r.rect, r.fill)),
            _ => None,
        })
        .collect()
}

/// 세션 소실(출처 mirror 워크스페이스 없음)이면 경로 막대 Up과 Refresh 버튼을 비활성 잉크로 그린다. Up 은 Refresh 바로 왼쪽이다.
#[test]
fn a_lost_session_draws_the_up_button_disabled() {
    let mut f = open_remote(None);
    f.data().current_dir = "/srv/app".into();
    // 세션 소실은 본문(연결 끊김 안내)도 바꾸므로 경로 막대 줄(crumb `srv` 와 같은 높이)의 글리프만 비교한다.
    let bar_glyphs = |shapes: &[egui::epaint::ClippedShape]| {
        let y = shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "srv" => {
                    Some(t.pos.y + t.galley.size().y * 0.5)
                }
                _ => None,
            })
            .expect("crumb srv");
        glyphs(shapes)
            .into_iter()
            .filter(|(r, _)| (r.center().y - y).abs() < 2.0)
            .collect::<Vec<_>>()
    };
    let alive = bar_glyphs(&f.shape_passes().pop().expect("pass"));
    f.data().mirror_ws_id = Some(f.ws + 1000);
    let lost = bar_glyphs(&f.shape_passes().pop().expect("pass"));
    assert!(
        alive.len() >= 2,
        "경로 막대 글리프(Up · Refresh): {alive:?}"
    );
    assert_eq!(alive.len(), lost.len());
    let changed: Vec<_> = alive
        .iter()
        .zip(&lost)
        .filter(|(a, l)| a.1 != l.1)
        .map(|(_, l)| *l)
        .collect();
    let disabled = crate::theme::theme().state_disabled_fg().to_egui();
    assert_eq!(changed.len(), 2, "Up과 Refresh: {changed:?}");
    let (up, ink) = *changed
        .iter()
        .min_by(|a, b| a.0.left().total_cmp(&b.0.left()))
        .unwrap();
    assert_eq!(ink, disabled);
    let right_of_up: Vec<_> = lost
        .iter()
        .filter(|(r, _)| (r.center().y - up.center().y).abs() < 1.0 && r.left() > up.right())
        .collect();
    assert_eq!(
        right_of_up.len(),
        1,
        "Up 오른쪽에는 Refresh 하나: {right_of_up:?}"
    );
    assert_eq!(right_of_up[0].1, disabled);
}

/// 세션 소실이면 상위 폴더 이동(Up·Alt+↑가 내는 NavigateUp)이 아무것도 하지 않는다. 세션이 있으면 상위로 간다.
#[test]
fn a_lost_session_ignores_navigate_up() {
    let mut f = open_remote(None);
    f.data().current_dir = "/srv/app".into();
    let engine = f.session.borrow_mut();
    let read = engine.read();
    let d = file_picker::instances::picker_of_mut(&mut f.payload).expect("picker payload");
    d.mirror_ws_id = Some(f.ws + 1000);
    assert!(matches!(
        super::apply::apply_action(
            d,
            &mut |intent| f.state.dispatch_intent(intent),
            &read,
            super::FilePickerAction::NavigateUp
        ),
        crate::adapters::ui::popup::PopupAction::None
    ));
    for action in [
        super::FilePickerAction::NavigateTo(0),
        super::FilePickerAction::Refresh,
    ] {
        let before = format!("{:?}", d.load);
        let _action =
            super::apply::apply_action(d, &mut |_| panic!("disabled action"), &read, action);
        assert_eq!(before, format!("{:?}", d.load));
    }
    assert_eq!(d.current_dir, "/srv/app", "세션 소실: 그대로");
    d.mirror_ws_id = Some(f.ws);
    assert!(matches!(
        super::apply::apply_action(
            d,
            &mut |intent| f.state.dispatch_intent(intent),
            &read,
            super::FilePickerAction::NavigateUp
        ),
        crate::adapters::ui::popup::PopupAction::None
    ));
    assert_eq!(d.current_dir, "/srv", "세션 있음: 상위로");
}
