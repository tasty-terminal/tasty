//! 설정 창 파일 선택기 popup 의 셸 구조. 메인 파일 선택기처럼 셸 타이틀바가 없고
//! 뷰가 그린 헤더 한 줄이 이동 손잡이다. 설정 창 PopupManager 로 실제 등록값을 그린다.
use super::*;
use tasty_utils::local_path::LocalPathExt as _;

const CONSUMER: &str = "file_chooser_popup_test";

fn screen_input() -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(2000.0, 1500.0),
        )),
        ..Default::default()
    }
}

fn pointer_input(pos: egui::Pos2, pressed: Option<bool>) -> egui::RawInput {
    let mut raw = screen_input();
    raw.events.push(egui::Event::PointerMoved(pos));
    if let Some(pressed) = pressed {
        raw.events.push(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    raw
}

fn opened() -> SettingsUiState {
    let mut st = SettingsUiState::new();
    st.open_file_chooser(
        CONSUMER,
        file_chooser::FileChooserMode::Open,
        Vec::new(),
        None,
    );
    assert!(st.popups.is_open(FILE_PICKER_POPUP_ID));
    st
}

/// 설정 창 프레임의 파일 선택 부분만 같은 context 로 이어 그린다. 누름·뗌은 여러 프레임에 걸친다.
fn run_frames(ctx: &egui::Context, st: &mut SettingsUiState, inputs: Vec<egui::RawInput>) {
    let th = crate::theme::theme();
    for raw in inputs {
        ctx.run_pass(raw, |ctx| {
            let chooser = &mut st.file_chooser;
            let closed = st.popups.draw_view_local(ctx, &mut |cx, ui, _| {
                if cx.id != FILE_PICKER_POPUP_ID {
                    return false;
                }
                chooser.draw(ui, &th, &mut cx.keys).done
            });
            if closed.contains(&FILE_PICKER_POPUP_ID) {
                st.file_chooser.cancel();
            }
        })
        .textures_delta
        .clear();
    }
}

fn header_rect(ctx: &egui::Context, st: &mut SettingsUiState) -> egui::Rect {
    run_frames(ctx, st, vec![screen_input()]);
    crate::adapters::ui::popup::reported_header_drag_rect(ctx, FILE_PICKER_POPUP_ID)
        .expect("설정 창 파일 선택기 뷰가 헤더 줄을 보고해야 한다")
}

/// 셸 타이틀바가 없으니 제목은 한 번만 칠해지고 popup 윗변의 헤더 줄 안에 있다.
#[test]
fn the_settings_chooser_has_no_shell_title_bar() {
    // 다른 시험의 전역 번역 초기화와 경쟁하지 않도록 그리기 전에 초기화한다.
    crate::i18n::init("en");
    let mut st = opened();
    let ctx = tasty_egui_theme::new_context();
    let header = header_rect(&ctx, &mut st);
    let p = st
        .popups
        .get_mut(FILE_PICKER_POPUP_ID)
        .expect("등록돼 있다");
    let popup = egui::Rect::from_min_size(p.pos, p.size);
    assert_eq!(header.top(), popup.top(), "헤더가 popup 윗변에서 시작한다");
    let title = file_chooser::chooser_title(false);
    let mut out = ctx.run_pass(screen_input(), |ctx| {
        let th = crate::theme::theme();
        let chooser = &mut st.file_chooser;
        st.popups.draw(
            ctx,
            &mut |id, ui| {
                if id.id == FILE_PICKER_POPUP_ID {
                    chooser.draw(ui, &th, &mut id.keys);
                }
            },
            None,
            &[],
        );
    });
    out.textures_delta.clear();
    let hits: Vec<egui::Rect> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == title => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(hits.len(), 1, "제목은 한 번만 칠해진다: {hits:?}");
    assert!(
        header.contains_rect(hits[0]),
        "제목 {hits:?} 이 헤더 {header:?} 밖에 있다"
    );
}

/// 헤더 오른쪽 끝 ✕ 로 닫으면 드래그가 가로채지 않고 결과는 Cancelled 다.
#[test]
fn the_settings_chooser_header_close_button_cancels() {
    let mut st = opened();
    let ctx = tasty_egui_theme::new_context();
    let header = header_rect(&ctx, &mut st);
    let close = egui::pos2(header.right() - header.height() / 2.0, header.center().y);
    run_frames(
        &ctx,
        &mut st,
        vec![
            screen_input(),
            pointer_input(close, None),
            pointer_input(close, Some(true)),
            pointer_input(close, Some(false)),
        ],
    );
    assert!(!st.popups.is_open(FILE_PICKER_POPUP_ID));
    assert_eq!(
        st.file_chooser.take_outcome(CONSUMER),
        Some(file_chooser::FileChooserOutcome::Cancelled)
    );
}

/// 헤더의 빈 곳을 끌면 popup 이 이동하고 닫히지 않는다.
#[test]
fn the_settings_chooser_header_drag_moves_the_popup() {
    let mut st = opened();
    let ctx = tasty_egui_theme::new_context();
    let header = header_rect(&ctx, &mut st);
    let before = st
        .popups
        .get_mut(FILE_PICKER_POPUP_ID)
        .expect("등록돼 있다")
        .pos;
    let grab = header.center();
    let delta = egui::vec2(-60.0, -40.0);
    run_frames(
        &ctx,
        &mut st,
        vec![
            screen_input(),
            pointer_input(grab, Some(true)),
            pointer_input(grab + delta * 0.5, None),
            pointer_input(grab + delta, None),
            pointer_input(grab + delta, Some(false)),
        ],
    );
    assert!(st.popups.is_open(FILE_PICKER_POPUP_ID));
    let after = st
        .popups
        .get_mut(FILE_PICKER_POPUP_ID)
        .expect("등록돼 있다")
        .pos;
    assert!(
        (after - before - delta).length() < 1.0,
        "헤더를 {delta:?} 끌었는데 popup 위치가 {before:?} → {after:?}"
    );
    assert_eq!(st.file_chooser.take_outcome(CONSUMER), None);
}

#[test]
fn remote_transfer_folder_size_and_cancel_preserve_the_draft() {
    let mut st = SettingsUiState::new();
    st.draft = Some(Settings::default());
    st.draft.as_mut().unwrap().remote_transfer.dir = "/original".into();
    st.open_file_chooser_at(
        "remote_transfer.folder",
        file_chooser::FileChooserMode::Folder,
        Vec::new(),
        None,
        Some(std::path::PathBuf::from("/")),
    );
    assert_eq!(
        st.popups.get_mut(FILE_PICKER_POPUP_ID).unwrap().size,
        file_chooser::folder_size()
    );
    st.file_chooser.cancel();
    apply_file_chooser_outcomes(&mut st);
    assert_eq!(st.draft.as_ref().unwrap().remote_transfer.dir, "/original");
}

/// Given 충돌 확인 위에 파일 선택이 열린 설정 창, When 그리면, Then Esc 주인은 포커스 인스턴스인 파일 선택이다.
/// When 파일 선택이 닫히면 Then 포커스 인스턴스가 없어 다음 프레임에는 Esc 주인이 없다.
#[test]
fn the_settings_escape_goes_to_the_focused_of_conflict_and_chooser() {
    let mut st = SettingsUiState::new();
    // intent-exempt: 설정 창 자체 관리자의 시험.
    st.popups.open_centered_focused(
        KEYBINDING_CONFLICT_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
    );
    st.open_file_chooser(
        CONSUMER,
        file_chooser::FileChooserMode::Open,
        Vec::new(),
        None,
    );
    let ctx = tasty_egui_theme::new_context();
    let owners = |st: &mut SettingsUiState| {
        let mut owners = Vec::new();
        ctx.run_pass(screen_input(), |ctx| {
            st.popups.draw_view_local(ctx, &mut |cx, _ui, owns_escape| {
                if owns_escape {
                    owners.push(cx.id);
                }
                false
            });
        })
        .textures_delta
        .clear();
        owners
    };
    assert_eq!(owners(&mut st), [FILE_PICKER_POPUP_ID]);
    st.popups.close(FILE_PICKER_POPUP_ID);
    let owners_after = owners(&mut st);
    assert!(owners_after.is_empty(), "{owners_after:?}");
}

// ── 별도 창 키 주인(W1). 시험은 창 `render`처럼 직전 패스 뒤 포커스 기록으로 값을 정해 패스마다 넣는다. ──

use crate::adapters::ui::popup::PopupInstanceId;
use crate::adapters::ui::popup::key_input::window_keys::{WindowFocusRecord, focusable_at_text};

fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn keys_input(events: Vec<egui::Event>) -> egui::RawInput {
    let mut raw = screen_input();
    raw.events = events;
    raw
}

/// 직전 패스 뒤 포커스 기록으로 정한 이 창의 W1 값.
fn next_owner(ctx: &egui::Context, st: &SettingsUiState) -> Option<PopupInstanceId> {
    st.popups
        .window_key_owner(ctx, WindowFocusRecord::read(ctx))
}

/// 설정 창 `render`처럼 W1 값을 `run` 전에 관리자에 두고 bare Esc 는 사건 입구처럼 키 주인에 넘긴 뒤
/// (`raw_pass_keys`) `draw`를 부른다.
fn keyed_run(
    ctx: &egui::Context,
    st: &mut SettingsUiState,
    mut raw: egui::RawInput,
    mut draw: impl FnMut(&egui::Context, &mut SettingsUiState),
) -> egui::FullOutput {
    let owner = next_owner(ctx, st);
    st.popups.raw_pass_keys(ctx, owner, &mut raw.events);
    {
        let mut output = ctx.run_pass(raw, |ctx| draw(ctx, st));
        output.textures_delta.clear();
        output
    }
}

/// W1 장면의 팝업: 설정 창 관리자에 더한 덮지 않는 팝업. 덮는 팝업(충돌 질문)은 기록과 관계없이 키 주인이라
/// (`window_uncovered`) 포커스 기록이 정하는 W1 은 덮지 않는 팝업에서만 갈린다.
const W1_POPUP: PopupId = "settings_w1_plain";

/// 창 위젯(`outside`)을 그린 뒤 설정 창 관리자의 팝업을 그린다. W1 팝업 본문은 `inside`가 그린다. 이 패스에
/// 세 번째 인자(키 주인)가 참이었던 팝업 id를 돌려준다.
fn w1_pass(
    ctx: &egui::Context,
    st: &mut SettingsUiState,
    events: Vec<egui::Event>,
    outside: &mut dyn FnMut(&mut egui::Ui),
    inside: &mut dyn FnMut(&mut egui::Ui),
) -> (Vec<PopupId>, egui::FullOutput) {
    let mut owners = Vec::new();
    let out = keyed_run(ctx, st, keys_input(events), |ctx, st| {
        st.popups.window_widget_takes_keys(ctx);
        ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui, |ui| outside(ui)));
        st.popups.draw_view_local(ctx, &mut |cx, ui, owns_keys| {
            if owns_keys {
                owners.push(cx.id);
            }
            if cx.id == W1_POPUP {
                inside(ui);
            }
            false
        });
    });
    (owners, out)
}

/// 설정 창 관리자에 W1 팝업을 더해 포커스를 주며 연다.
fn w1_open() -> SettingsUiState {
    let mut st = SettingsUiState::new();
    st.popups
        .register(crate::adapters::ui::popup::PopupState::new(
            W1_POPUP,
            "w1",
            egui::vec2(340.0, 120.0),
            tasty_model::popup_kind::PopupScope::Window,
        ));
    // intent-exempt: 설정 창 자체 관리자의 시험.
    st.popups
        .open_centered_focused(W1_POPUP, tasty_model::popup_kind::PopupScope::Window);
    st
}

fn w1_instance(st: &SettingsUiState) -> PopupInstanceId {
    st.popups
        .focused_dismissal_target()
        .map(|(_, iid, _)| iid)
        .expect("the W1 popup is focused")
}

fn outside_edit(id: egui::Id) -> impl FnMut(&mut egui::Ui) {
    let mut text = String::new();
    move |ui| {
        ui.add(egui::TextEdit::singleline(&mut text).id(id));
    }
}

fn focused(ctx: &egui::Context) -> Option<egui::Id> {
    ctx.memory(|m| m.focused())
}

/// Given W1 팝업 + 창 위젯에 포커스, When 같은 패스에 팝업 안을 누르면, Then 그 패스 키는 밖이고 다음 패스부터 팝업이다.
#[test]
fn a_click_into_the_popup_takes_keys_from_the_next_pass() {
    let mut st = w1_open();
    let ctx = tasty_egui_theme::new_context();
    let outside_id = egui::Id::unique("w1-outside");
    let mut outside = outside_edit(outside_id);
    let mut inside = |ui: &mut egui::Ui| {
        ui.label("inside label");
    };
    // 연 첫 패스는 본문을 칠하지 않는다. 다음 패스 출력에서 글자 자리를 찾는다.
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    let (_, out) = w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside);
    ctx.memory_mut(|m| m.request_focus(outside_id));
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    assert_eq!(next_owner(&ctx, &st), None, "the pass starts outside");
    let label = out
        .shapes
        .iter()
        .find_map(|c| match &c.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == "inside label" => {
                Some(egui::Rect::from_min_size(t.pos, t.galley.size()).center())
            }
            _ => None,
        })
        .expect("the popup body is painted");
    let click = vec![
        egui::Event::PointerMoved(label),
        egui::Event::PointerButton {
            pos: label,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos: label,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    let (owners, _) = w1_pass(&ctx, &mut st, click, &mut outside, &mut inside);
    assert!(
        owners.is_empty(),
        "the click pass keeps the start owner: {owners:?}"
    );
    let (owners, _) = w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside);
    assert_eq!(owners, [W1_POPUP]);
}

/// Given W1 팝업 + 창 위젯에 포커스, When Tab으로 팝업 안에 들어가면, Then 그 패스 키는 밖이고 다음 패스부터 팝업이다.
#[test]
fn tab_into_the_popup_takes_keys_from_the_next_pass() {
    let mut st = w1_open();
    let ctx = tasty_egui_theme::new_context();
    let outside_id = egui::Id::unique("w1-outside");
    let mut outside = outside_edit(outside_id);
    let mut inside = |ui: &mut egui::Ui| {
        drop(ui.button("inside"));
    };
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    ctx.memory_mut(|m| m.request_focus(outside_id));
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    assert_eq!(next_owner(&ctx, &st), None, "the pass starts outside");
    let tab = vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)];
    let (owners, _) = w1_pass(&ctx, &mut st, tab, &mut outside, &mut inside);
    assert!(
        owners.is_empty(),
        "the Tab pass keeps the start owner: {owners:?}"
    );
    let layer = WindowFocusRecord::read(&ctx).layer();
    assert_eq!(
        layer.map(|l| l.order),
        Some(egui::Order::Foreground),
        "Tab moved the focus into the popup"
    );
    let (owners, _) = w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside);
    assert_eq!(owners, [W1_POPUP]);
}

/// Given 키 주인인 W1 팝업 안 버튼에 포커스, When Tab, Then 포커스가 다음 버튼으로 간다(패스 시작 raw 처리).
#[test]
fn tab_moves_between_popup_buttons() {
    let mut st = w1_open();
    let ctx = tasty_egui_theme::new_context();
    let mut outside = |_: &mut egui::Ui| {};
    let mut inside = |ui: &mut egui::Ui| {
        drop(ui.button("first"));
        drop(ui.button("second"));
    };
    // 연 첫 패스는 본문을 칠하지 않는다. 다음 패스 출력에서 글자 자리를 찾는다.
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    let (_, out) = w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside);
    let first = focusable_at_text(&ctx, &out, "first", egui::Order::Foreground);
    let second = focusable_at_text(&ctx, &out, "second", egui::Order::Foreground);
    ctx.memory_mut(|m| m.request_focus(first));
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    let tab = vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)];
    let (owners, _) = w1_pass(&ctx, &mut st, tab, &mut outside, &mut inside);
    assert_eq!(owners, [W1_POPUP], "keys are the popup's");
    assert_eq!(focused(&ctx), Some(second));
}

/// Given 앞 패스에 포커스를 가진 창 위젯, When 이번 패스에 그 위젯을 그리지 않으면, Then `end_pass`가 포커스를
/// 풀어 기록이 없고 키 주인은 포커스 인스턴스다.
#[test]
fn a_vanished_focus_widget_counts_as_no_record() {
    let mut st = w1_open();
    let ctx = tasty_egui_theme::new_context();
    let outside_id = egui::Id::unique("w1-outside");
    let mut outside = outside_edit(outside_id);
    let mut none = |_: &mut egui::Ui| {};
    let mut inside = |_: &mut egui::Ui| {};
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    ctx.memory_mut(|m| m.request_focus(outside_id));
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    assert_eq!(
        next_owner(&ctx, &st),
        None,
        "the drawn widget holds the focus"
    );
    drop(w1_pass(&ctx, &mut st, vec![], &mut none, &mut inside));
    assert_eq!(focused(&ctx), None);
    assert_eq!(WindowFocusRecord::read(&ctx).layer(), None);
    assert_eq!(next_owner(&ctx, &st), Some(w1_instance(&st)));
    let (owners, _) = w1_pass(&ctx, &mut st, vec![], &mut none, &mut inside);
    assert_eq!(owners, [W1_POPUP]);
}

/// Given W1 팝업 버튼에 포커스, When 아래 방향키, Then `end_pass`가 팝업 밖 입력칸으로 옮긴 포커스를 기록이 읽어
/// 다음 패스에는 키 주인이 없다.
#[test]
fn focus_moved_by_the_pass_end_is_read_next_pass() {
    let mut st = w1_open();
    let ctx = tasty_egui_theme::new_context();
    let outside_id = egui::Id::unique("w1-below");
    let mut inside = |ui: &mut egui::Ui| {
        drop(ui.button("only"));
    };
    let mut nothing = |_: &mut egui::Ui| {};
    // 연 첫 패스는 본문을 칠하지 않는다. 다음 패스 출력에서 글자 자리를 찾는다.
    drop(w1_pass(&ctx, &mut st, vec![], &mut nothing, &mut inside));
    let (_, out) = w1_pass(&ctx, &mut st, vec![], &mut nothing, &mut inside);
    let popup = {
        let p = st.popups.get_mut(W1_POPUP).expect("registered");
        egui::Rect::from_min_size(p.pos, p.size)
    };
    let button = focusable_at_text(&ctx, &out, "only", egui::Order::Foreground);
    // 방향 탐색은 ±45° 원뿔 안만 본다. 입력칸을 버튼과 같은 가로 범위로 팝업 바로 아래에 둔다.
    let button_rect = ctx
        .viewport(|v| v.prev_pass.widgets.get(button).map(|w| w.rect))
        .expect("the button was drawn");
    let below = egui::Rect::from_center_size(
        egui::pos2(button_rect.center().x, popup.bottom() + 40.0),
        egui::vec2(button_rect.width(), 24.0),
    );
    let mut text = String::new();
    let mut outside = |ui: &mut egui::Ui| {
        ui.put(below, egui::TextEdit::singleline(&mut text).id(outside_id));
    };
    ctx.memory_mut(|m| m.request_focus(button));
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    assert_eq!(next_owner(&ctx, &st), Some(w1_instance(&st)));
    let down = vec![key_event(egui::Key::ArrowDown, egui::Modifiers::NONE)];
    drop(w1_pass(&ctx, &mut st, down, &mut outside, &mut inside));
    assert_eq!(
        focused(&ctx),
        Some(outside_id),
        "the pass end moved the focus"
    );
    assert!(ctx.viewport(|v| v.prev_pass.widgets.get(outside_id).is_some()));
    let (owners, _) = w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside);
    assert!(owners.is_empty(), "{owners:?}");
}

/// Given W1 팝업 안 첫 위젯에 포커스, When Shift+Tab(안→밖), Then 그 패스 뒤 기록은 아직 안쪽이라 다음 패스는
/// 팝업 것이고 그다음 패스부터 밖이다.
#[test]
fn shift_tab_out_of_the_popup_is_one_pass_late() {
    let mut st = w1_open();
    let ctx = tasty_egui_theme::new_context();
    let outside_id = egui::Id::unique("w1-outside");
    let mut outside = outside_edit(outside_id);
    let mut inside = |ui: &mut egui::Ui| {
        drop(ui.button("first"));
    };
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    let first_inside = ctx.viewport(|v| {
        let widgets = &v.prev_pass.widgets;
        widgets
            .layer_ids()
            .filter(|l| l.order == egui::Order::Foreground)
            .flat_map(|l| widgets.get_layer(l))
            .find(|w| w.sense.is_focusable())
            .map(|w| w.id)
            .expect("the popup has a focusable widget")
    });
    ctx.memory_mut(|m| m.request_focus(first_inside));
    drop(w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside));
    assert_eq!(next_owner(&ctx, &st), Some(w1_instance(&st)));
    let back = vec![key_event(egui::Key::Tab, egui::Modifiers::SHIFT)];
    drop(w1_pass(&ctx, &mut st, back, &mut outside, &mut inside));
    assert_eq!(
        focused(&ctx),
        Some(first_inside),
        "Previous applies next pass"
    );
    let (owners, _) = w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside);
    assert_eq!(owners, [W1_POPUP]);
    assert_ne!(focused(&ctx), Some(first_inside));
    let (owners, _) = w1_pass(&ctx, &mut st, vec![], &mut outside, &mut inside);
    assert!(owners.is_empty(), "{owners:?}");
}

/// Given 패스 N-1에 창 위젯 레이어에 그린 id, When 패스 N에 같은 id를 W1 팝업 안에 그리고 포커스가 남으면,
/// Then 기록은 패스 N 레이어(팝업)를 본다. `read_response`는 N-1 레이어를 먼저 돌려준다.
#[test]
fn the_record_reads_this_pass_layer_not_the_one_before() {
    let mut st = w1_open();
    let ctx = tasty_egui_theme::new_context();
    let moving = egui::Id::unique("w1-moving");
    let mut draw_here = |ui: &mut egui::Ui| {
        let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(40.0, 20.0));
        drop(ui.interact(rect, moving, egui::Sense::click()));
    };
    let mut nothing = |_: &mut egui::Ui| {};
    drop(w1_pass(&ctx, &mut st, vec![], &mut draw_here, &mut nothing));
    ctx.memory_mut(|m| m.request_focus(moving));
    drop(w1_pass(&ctx, &mut st, vec![], &mut draw_here, &mut nothing));
    assert_eq!(next_owner(&ctx, &st), None, "drawn in the window layer");
    let mut draw_inside = |ui: &mut egui::Ui| {
        let rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(40.0, 20.0));
        drop(ui.interact(rect, moving, egui::Sense::click()));
    };
    drop(w1_pass(
        &ctx,
        &mut st,
        vec![],
        &mut nothing,
        &mut draw_inside,
    ));
    assert_eq!(focused(&ctx), Some(moving));
    assert_eq!(
        ctx.read_response(moving).map(|r| r.layer_id.order),
        Some(egui::Order::Background),
        "read_response still answers the pass before"
    );
    assert_eq!(next_owner(&ctx, &st), Some(w1_instance(&st)));
}

// ── 설정 창 전체(`draw_settings_panel`)로 그리는 충돌 질문 장면 ──

struct Panel {
    settings: Settings,
    tap: Option<String>,
    formats: FileFormatRegistry,
    handlers: FileHandlerRegistry,
}

/// `new_tab`에 `new_workspace`의 키를 녹화해 충돌 확인을 기다리는 설정 창.
fn conflicting_panel() -> (Panel, SettingsUiState) {
    crate::i18n::init("en");
    let settings = Settings::default();
    let mut st = SettingsUiState::new();
    st.font_families = Some(Vec::new());
    st.pending_binding = Some(conflicting_binding(&settings));
    let panel = Panel {
        settings,
        tap: None,
        formats: FileFormatRegistry::new(std::sync::Arc::new(
            tasty_file_format::FileFormatRegistry::new(),
        )),
        handlers: FileHandlerRegistry::new(std::sync::Arc::new(
            tasty_file_handler::FileHandlerRegistry::new(),
        )),
    };
    (panel, st)
}

/// `new_tab`에 `new_workspace`의 키를 녹화해 충돌 확인을 기다리는 값.
pub(super) fn conflicting_binding(settings: &Settings) -> PendingBinding {
    let combo = settings
        .keybindings
        .get_bindings("new_workspace")
        .and_then(|b| b.first())
        .cloned()
        .expect("new_workspace has a default key");
    let (conflicting, conflicting_idx) = settings
        .keybindings
        .find_conflict("new_tab", &combo)
        .expect("the key conflicts");
    PendingBinding {
        target_field: "new_tab".into(),
        target_idx: 0,
        combo,
        conflicting_field: conflicting.into(),
        conflicting_idx,
        bare_target: None,
        bare_raw_key: String::new(),
        conflicting_bare: None,
        conflicting_label: None,
    }
}

fn panel_pass(
    ctx: &egui::Context,
    p: &mut Panel,
    st: &mut SettingsUiState,
    raw: egui::RawInput,
) -> egui::FullOutput {
    keyed_run(ctx, st, raw, |ctx, st| {
        let action = draw_settings_panel(
            ctx,
            SettingsPanelCtx {
                settings: &mut p.settings,
                ui_state: st,
                captured_double_tap: &mut p.tap,
                file_format: &p.formats,
                file_handler: &p.handlers,
            },
        );
        assert_eq!(action, None, "the panel was not saved or cancelled");
    })
}

/// 충돌 확인을 열고 L2 사이드바 필터 입력칸에 egui 포커스를 준다. 충돌 질문은 창을 덮으므로 패스 시작 키 주인은 충돌
/// 질문이다(`window_uncovered`). 덮인 필터는 창 하한(`PopupManager::window_cover_floor`) 아래라 그 포커스를 놓는다.
fn conflict_with_outside_focus(
    ctx: &egui::Context,
    p: &mut Panel,
    st: &mut SettingsUiState,
    screen: egui::Vec2,
) {
    let raw = || {
        let mut raw = screen_input();
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen));
        raw
    };
    let out = panel_pass(ctx, p, st, raw());
    assert!(st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
    let filter = focusable_at_text(
        ctx,
        &out,
        t("settings.filter.sections"),
        egui::Order::Background,
    );
    ctx.memory_mut(|m| m.request_focus(filter));
    drop(panel_pass(ctx, p, st, raw()));
    assert_eq!(
        focused(ctx),
        None,
        "the covered filter gives up the egui focus"
    );
    assert_eq!(WindowFocusRecord::read(ctx).layer().map(|l| l.order), None);
    assert_eq!(
        next_owner(ctx, st),
        Some(conflict_instance(st)),
        "the covering conflict keeps the keys over the filter focus"
    );
}

fn conflict_instance(st: &SettingsUiState) -> PopupInstanceId {
    st.popups
        .instances_of(KEYBINDING_CONFLICT_POPUP_ID)
        .next()
        .expect("the conflict is open")
        .instance
}

/// Given 창을 덮는 충돌 질문 + 직전 패스 egui 포커스가 밖 입력칸, When Esc, Then 덮인 입력칸은 Esc 를 받지 않고
/// 충돌 질문이 받아 닫히며 대기 단축키는 적용하지 않고 지운다.
#[test]
fn escape_over_an_outside_input_focus_closes_the_covering_conflict() {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    conflict_with_outside_focus(&ctx, &mut p, &mut st, egui::vec2(2000.0, 1500.0));
    let before = st.draft.as_ref().expect("draft").keybindings.clone();
    let esc = keys_input(vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)]);
    drop(panel_pass(&ctx, &mut p, &mut st, esc));
    drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
    assert!(!st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
    assert!(st.pending_binding.is_none());
    assert_eq!(st.draft.as_ref().expect("draft").keybindings, before);
}

/// Given 창을 덮는 충돌 질문(`pending_binding` 있음) + 직전 패스 egui 포커스가 밖 입력칸, When Enter, Then 충돌 질문이
/// 그 키를 받아 대기 단축키를 적용하고 닫는다.
#[test]
fn enter_over_an_outside_input_focus_answers_the_covering_conflict() {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    conflict_with_outside_focus(&ctx, &mut p, &mut st, egui::vec2(2000.0, 1500.0));
    let combo = st.pending_binding.as_ref().expect("pending").combo.clone();
    let enter = keys_input(vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)]);
    drop(panel_pass(&ctx, &mut p, &mut st, enter));
    drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
    assert!(!st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
    assert!(st.pending_binding.is_none());
    assert!(applied(&st, &combo));
}

/// Given 충돌 질문 + 밖 입력칸 포커스, When 단축키 행 줄 쌓기가 바뀌어 같은 입력으로 다시 그리는 패스, Then 반환 뒤
/// 기록은 밖 입력칸이어도 키 주인은 덮는 충돌 질문이고 다음 패스 뒤 팝업과 대기 단축키가 남는다.
#[test]
fn a_discarded_pass_keeps_the_covering_conflict_the_owner() {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    // 이 폭에서는 단축키 탭을 처음 그리는 패스에 행이 쌓기로 바뀐다(측정 560 → 2패스, 640 이상 → 1패스).
    let screen = egui::vec2(560.0, 1500.0);
    conflict_with_outside_focus(&ctx, &mut p, &mut st, screen);
    let raw = || {
        let mut raw = screen_input();
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen));
        raw
    };
    // 단축키 탭의 행은 처음 그릴 때 좁은 폭에서 쌓기로 바뀌어 `request_discard`를 부른다.
    st.active_tab = SettingsTab::Keybindings;
    let out = panel_pass(&ctx, &mut p, &mut st, raw());
    assert_eq!(out.platform_output.num_completed_passes, 2);
    assert_eq!(
        WindowFocusRecord::read(&ctx).layer().map(|l| l.order),
        None,
        "the record after the return holds no covered widget"
    );
    assert_eq!(next_owner(&ctx, &st), Some(conflict_instance(&st)));
    drop(panel_pass(&ctx, &mut p, &mut st, raw()));
    assert!(st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
    assert!(st.pending_binding.is_some());
}

// ── 충돌 질문·설정 창 선택기의 Esc(중앙 단계). 패스마다 `draw_settings_panel`을 부르고, Esc 판정은 창 사건 입구처럼
// 사건 시점에 정한다. ──

/// `panel_pass`와 같고 이 패스 입력의 Esc 를 별도 창 사건 입구처럼 사건 시점에 판정한다. `bare` 면 수식키 없는 Esc 로
/// 보고 그 Esc 를 키 주인에 넘긴다(`raw_pass_keys`). 아니면(비-macOS Win·Super 를 누른 채 친 Esc) 보통 키처럼 그 몫을
/// 지금 노드에 묶고 egui 입력에 둔다(`bind_window_key`). 패스마다 그 패스 `raw.events` 수를 돌려준다.
#[cfg(not(target_os = "macos"))]
fn entered_pass(
    ctx: &egui::Context,
    p: &mut Panel,
    st: &mut SettingsUiState,
    mut raw: egui::RawInput,
    bare: bool,
) -> (egui::FullOutput, Vec<usize>) {
    let owner = next_owner(ctx, st);
    if bare {
        st.popups.raw_pass_keys(ctx, owner, &mut raw.events);
    } else {
        st.popups.bind_window_key(ctx);
        st.popups.set_window_run_owner(owner);
    }
    let mut raws = Vec::new();
    let mut out = ctx.run_pass(raw, |ctx| {
        raws.push(ctx.input(|i| i.raw.events.len()));
        let action = draw_settings_panel(
            ctx,
            SettingsPanelCtx {
                settings: &mut p.settings,
                ui_state: st,
                captured_double_tap: &mut p.tap,
                file_format: &p.formats,
                file_handler: &p.handlers,
            },
        );
        assert_eq!(action, None, "the panel was not saved or cancelled");
    });
    out.textures_delta.clear();
    (out, raws)
}

fn escape_key() -> egui::Event {
    key_event(egui::Key::Escape, egui::Modifiers::NONE)
}

/// 충돌 질문을 열고 두 패스 그려(처음 나타난 영역은 크기만 잰다) 키 주인이 충돌 질문임을 단정한다. 녹화한 단축키와
/// 마지막 출력을 돌려준다.
fn conflict_shown(
    ctx: &egui::Context,
    p: &mut Panel,
    st: &mut SettingsUiState,
) -> (String, egui::FullOutput) {
    let combo = st.pending_binding.as_ref().expect("pending").combo.clone();
    drop(panel_pass(ctx, p, st, screen_input()));
    let out = panel_pass(ctx, p, st, screen_input());
    assert!(st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
    assert_eq!(
        next_owner(ctx, st),
        Some(conflict_instance(st)),
        "W1 키 주인이 충돌 질문이다"
    );
    (combo, out)
}

/// 별도 창 사건 입구(`view::window_input` 하네스)로 키를 받고 제품과 같은 순서 함수로 설정 창을 그리는 패스를
/// 남은 몫이 없을 때까지 돌리고 빈 패스 하나를 더 그린다. 마지막 패스의 출력을 돌려준다.
fn drain_settings(
    h: &mut crate::view::window_input::tests::Harness,
    p: &mut Panel,
    st: &mut SettingsUiState,
) -> egui::FullOutput {
    loop {
        let more = h.has_input();
        let mut out = h.run_pass(st, |ctx, pass| {
            let action = draw_settings_panel(
                ctx,
                SettingsPanelCtx {
                    settings: &mut p.settings,
                    ui_state: &mut *pass.state,
                    captured_double_tap: &mut p.tap,
                    file_format: &p.formats,
                    file_handler: &p.handlers,
                },
            );
            assert_eq!(action, None, "the panel was not saved or cancelled");
        });
        out.textures_delta.clear();
        if !more {
            return out;
        }
    }
}

/// 설정 창 폴더 선택기를 `start` 에서 열고 읽기를 빈 목록으로 끝낸 뒤(확정할 수 있다) 별도 창 사건 입구 하네스로
/// 그려 W1 키 주인임을 단정한다. 버튼 자리를 찾을 출력을 돌려준다.
fn loaded_chooser(
    h: &mut crate::view::window_input::tests::Harness,
    p: &mut Panel,
    st: &mut SettingsUiState,
    start: std::path::PathBuf,
) -> egui::FullOutput {
    st.open_file_chooser_at(
        CONSUMER,
        file_chooser::FileChooserMode::Folder,
        Vec::new(),
        None,
        Some(start),
    );
    st.file_chooser.read_empty_for_test();
    drop(drain_settings(h, p, st));
    let out = drain_settings(h, p, st);
    assert_eq!(
        next_owner(&h.ctx, st),
        Some(chooser_instance(st)),
        "W1 키 주인이 선택기다"
    );
    out
}

/// 읽기를 끝낸 설정 창 폴더 선택기에 별도 창 사건 입구로 bare Esc 와 확정 버튼 클릭을 `escape_first` 순서로 보낸다.
/// (결과, 선택기가 열린 채인지, 시작 폴더).
fn escape_and_confirm(
    escape_first: bool,
) -> (
    Option<file_chooser::FileChooserOutcome>,
    bool,
    std::path::PathBuf,
) {
    let (mut p, mut st) = plain_panel();
    let mut h = crate::view::window_input::tests::Harness::new();
    let start = std::env::temp_dir();
    let out = loaded_chooser(&mut h, &mut p, &mut st, start.clone());
    let confirm = text_rect_in(&out, t("picker.folder.confirm")).center();
    if escape_first {
        h.key(&mut st, egui::Key::Escape, None);
        h.click(&mut st, confirm);
    } else {
        h.click(&mut st, confirm);
        h.key(&mut st, egui::Key::Escape, None);
    }
    drop(drain_settings(&mut h, &mut p, &mut st));
    (
        st.file_chooser.take_outcome(CONSUMER),
        st.popups.is_open(FILE_PICKER_POPUP_ID),
        start,
    )
}

/// Given 읽기를 끝낸 설정 창 폴더 선택기, When 별도 창 사건 입구로 bare Esc 뒤 확정 버튼 클릭이 오면, Then
/// Esc 몫이 먼저 그려져 선언(`PopupEscape::Close`)대로 중앙 단계가 선택기를 닫고 결과는 취소다. 클릭은 닫힌 선택기에
/// 가지 않는다.
#[test]
fn escape_then_confirm_click_cancels_the_chooser() {
    let (outcome, open, _) = escape_and_confirm(true);
    assert_eq!(outcome, Some(file_chooser::FileChooserOutcome::Cancelled));
    assert!(!open, "선택기가 닫힌다");
}

/// Given 읽기를 끝낸 설정 창 폴더 선택기, When 확정 버튼 클릭 뒤 bare Esc 가 오면, Then 클릭이 먼저
/// 그려져 시작 폴더를 확정한다. 뒤의 Esc 는 닫힌 선택기를 취소하지 않는다.
#[test]
fn confirm_click_then_escape_picks_the_file() {
    let (outcome, open, start) = escape_and_confirm(false);
    assert_eq!(
        outcome,
        Some(file_chooser::FileChooserOutcome::Confirmed(vec![
            start.to_string_lossy().into_owned()
        ]))
    );
    assert!(!open, "선택기가 닫힌다");
}

/// 설정 창 관리자의 선택기를 별도 창 사건 입구 하네스의 패스로 남은 몫이 없을 때까지 그린다(본문 호출은 설정 창
/// 그리기와 같다). 그 프레임들에 선택기가 닫힌 사유(`draw_view_local` 이 꺼낸 닫기 큐)와 마지막 출력을 돌려준다.
fn chooser_close_reasons(
    h: &mut crate::view::window_input::tests::Harness,
    st: &mut SettingsUiState,
) -> (
    Vec<crate::adapters::ui::popup::PopupCloseReason>,
    egui::FullOutput,
) {
    let th = crate::theme::theme();
    let mut reasons = Vec::new();
    loop {
        let more = h.has_input();
        let mut out = h.run_pass(st, |ctx, pass| {
            let st = &mut *pass.state;
            st.popups.window_widget_takes_keys(ctx);
            let chooser = &mut st.file_chooser;
            let closed = st.popups.draw_view_local(ctx, &mut |cx, ui, _| {
                if cx.id != FILE_PICKER_POPUP_ID {
                    return false;
                }
                chooser.draw(ui, &th, &mut cx.keys).done
            });
            if closed.contains(&FILE_PICKER_POPUP_ID) {
                st.file_chooser.cancel();
            }
            reasons.extend(closed.reasons_of(&FILE_PICKER_POPUP_ID));
        });
        out.textures_delta.clear();
        if !more {
            return (reasons, out);
        }
    }
}

/// 설정 창 선택기를 열고 별도 창 사건 입구 하네스로 두 번 그린다. 버튼 자리를 찾을 출력을 돌려준다.
fn reasons_chooser(
    h: &mut crate::view::window_input::tests::Harness,
    st: &mut SettingsUiState,
) -> egui::FullOutput {
    drop(chooser_close_reasons(h, st));
    let (reasons, out) = chooser_close_reasons(h, st);
    assert!(reasons.is_empty(), "열린 채다: {reasons:?}");
    out
}

/// Given 설정 창 선택기, When 별도 창 사건 입구로 bare Esc 가 오면, Then 선언대로 중앙 단계가 닫고 닫기
/// 사유는 Escape 다(관측점: `draw_view_local` 이 사유를 버리지 않고 꺼낸 닫기 큐). 결과는 취소다.
#[test]
fn escape_closes_the_separate_chooser_with_the_escape_reason() {
    let mut st = opened();
    let mut h = crate::view::window_input::tests::Harness::new();
    drop(reasons_chooser(&mut h, &mut st));
    h.key(&mut st, egui::Key::Escape, None);
    let (reasons, _) = chooser_close_reasons(&mut h, &mut st);
    assert_eq!(
        reasons,
        vec![crate::adapters::ui::popup::PopupCloseReason::Escape]
    );
    assert_eq!(
        st.file_chooser.take_outcome(CONSUMER),
        Some(file_chooser::FileChooserOutcome::Cancelled)
    );
}

/// Given 설정 창 선택기, When 취소 버튼을 클릭하면, Then 본문이 끝내 닫기 사유는 Command 다.
#[test]
fn the_cancel_button_closes_the_separate_chooser_with_the_command_reason() {
    let mut st = opened();
    let mut h = crate::view::window_input::tests::Harness::new();
    let out = reasons_chooser(&mut h, &mut st);
    let cancel = text_rect_in(&out, t("button.cancel")).center();
    h.click(&mut st, cancel);
    let (reasons, _) = chooser_close_reasons(&mut h, &mut st);
    assert_eq!(
        reasons,
        vec![crate::adapters::ui::popup::PopupCloseReason::Command]
    );
    assert_eq!(
        st.file_chooser.take_outcome(CONSUMER),
        Some(file_chooser::FileChooserOutcome::Cancelled)
    );
}

/// 충돌 질문을 띄운 설정 창에 별도 창 사건 입구로 키 둘을 보내고 끊은 수를 돌려준다.
fn conflict_keys(keys: [egui::Key; 2]) -> (Panel, SettingsUiState, String, usize) {
    let (mut p, mut st) = conflicting_panel();
    let mut h = crate::view::window_input::tests::Harness::new();
    let ctx = h.ctx.clone();
    let (combo, _) = conflict_shown(&ctx, &mut p, &mut st);
    for key in keys {
        h.key(&mut st, key, None);
    }
    let cuts = h.cuts.len();
    drain_settings(&mut h, &mut p, &mut st);
    (p, st, combo, cuts)
}

/// Given 키 주인 충돌 질문, When 한 입력 묶음에 bare Esc 뒤 Y 가 오면, Then 별도 창 사건 입구가 Esc 몫 뒤에서
/// 끊어(조건 8 뒤 경계) Esc 패스가 질문을 닫고 Y 는 닫힌 질문에 가지 않아 바인딩은 적용되지 않는다. Esc 가 사건 시점에
/// 질문의 포커스를 풀어도 창을 덮는 질문은 Y 시점에도 노드다(덮인 창 위젯은 포커스 노드가 될 수 없다). 그래서 Y 는
/// 질문 몫이고 끊는 자리는 Esc 몫 뒤 하나다.
#[test]
fn escape_then_yes_on_the_conflict_question_applies_nothing() {
    let (_p, st, combo, cuts) = conflict_keys([egui::Key::Escape, egui::Key::Y]);
    assert_eq!(cuts, 1, "Esc 몫과 Y 몫으로 나뉜다");
    assert!(!applied(&st, &combo), "바인딩이 적용되지 않는다");
    assert!(!st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID), "닫힌다");
    assert!(st.pending_binding.is_none(), "Esc 가 대기를 취소한다");
}

/// Given 키 주인 충돌 질문, When 한 입력 묶음에 Y 뒤 bare Esc 가 오면, Then Esc 앞에서 끊기든(조건 8 앞 경계)
/// 한 패스에 함께 그리든 Y 가 먼저라 바인딩이 적용되고 질문이 닫힌다.
#[test]
fn yes_then_escape_on_the_conflict_question_applies_the_binding() {
    let (_p, st, combo, _cuts) = conflict_keys([egui::Key::Y, egui::Key::Escape]);
    assert!(applied(&st, &combo), "바인딩이 적용된다");
    assert!(!st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID), "닫힌다");
}

/// 녹화한 단축키가 대상 칸(`new_tab` 첫 칸)에 들어갔는지.
fn applied(st: &SettingsUiState, combo: &String) -> bool {
    st.draft
        .as_ref()
        .and_then(|d| d.keybindings.get_bindings("new_tab"))
        .and_then(|b| b.first())
        == Some(combo)
}

fn text_rect_in(out: &egui::FullOutput, wanted: &str) -> egui::Rect {
    fn walk(shape: &egui::epaint::Shape, wanted: &str, found: &mut Option<egui::Rect>) {
        match shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == wanted => {
                *found = Some(egui::Rect::from_min_size(t.pos, t.galley.size()));
            }
            egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| walk(s, wanted, found)),
            _ => {}
        }
    }
    let mut found = None;
    for c in &out.shapes {
        walk(&c.shape, wanted, &mut found);
    }
    found.unwrap_or_else(|| panic!("{wanted} was painted"))
}

fn button_event(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// T-4a3-7: Given 키 주인 충돌 질문, When Esc 가 오면, Then 그 패스에 닫히고 대기 단축키가 비었다.
#[test]
fn conflict_escape_clears_the_pending_binding_in_the_same_pass() {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    conflict_shown(&ctx, &mut p, &mut st);
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![escape_key()]),
    ));
    assert!(
        !st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID),
        "그 패스에 닫힌다"
    );
    assert!(st.pending_binding.is_none(), "대기 단축키가 빈다");
}

/// T-4a3-K3c: Given 키 주인 충돌 질문, When 사건 시점에 수식키 없는 Esc 로 정한 패스를 Super 가 눌린 채 그리면, Then
/// 그 패스에 닫히고 대기 단축키가 비었다(중앙 사건은 사건 시점 판정으로 정한다).
#[cfg(not(target_os = "macos"))]
#[test]
fn a_bare_escape_closes_the_conflict_even_if_super_is_down_at_render() {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    conflict_shown(&ctx, &mut p, &mut st);
    tasty_key_match::note_modifiers(&ctx, winit::keyboard::ModifiersState::SUPER);
    assert!(
        tasty_key_match::super_held(&ctx),
        "render 시점에 Super 가 눌려 있다"
    );
    drop(entered_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![escape_key()]),
        true,
    ));
    assert!(!st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
    assert!(st.pending_binding.is_none());
}

/// T-4a3-K3d: Given 키 주인 충돌 질문, When 사건 시점에 Super 를 누른 채 친 Esc 를 Super 를 뗀 뒤 그리면(그리기 시점
/// 값으로는 bare 로 보인다), Then 첫 패스 뒤 거부 표지가 서지 않고 열린 채이며, 다음 프레임 뒤에도 열린 채 대기 단축키가
/// 남는다.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_super_escape_does_not_close_the_conflict_after_super_is_released() {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    conflict_shown(&ctx, &mut p, &mut st);
    tasty_key_match::note_modifiers(&ctx, winit::keyboard::ModifiersState::empty());
    assert!(
        !tasty_key_match::super_held(&ctx),
        "render 시점에 Super 가 놓였다"
    );
    drop(entered_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![escape_key()]),
        false,
    ));
    assert!(!st.conflict_cancelled, "거부 표지가 서지 않는다");
    assert!(st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
    drop(entered_pass(&ctx, &mut p, &mut st, screen_input(), false));
    assert!(
        st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID),
        "다음 프레임에도 열린 채다"
    );
    assert!(st.pending_binding.is_some());
}

/// T-4a3-K3e: Given 키 주인 충돌 질문, When 단축키 행 줄 쌓기가 바뀌어 같은 입력을 다시 그리는 프레임에 창이 넘긴
/// 수식키 없는 Esc 가 오면, Then 첫 패스 뒤 닫히고 대기 단축키가 비며, 다시 그린 패스는 다시 닫거나 적용하지 않는다.
#[test]
fn a_discarded_pass_does_not_close_or_apply_again() {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    let screen = egui::vec2(560.0, 1500.0);
    let raw = |events: Vec<egui::Event>| {
        let mut raw = screen_input();
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen));
        raw.events = events;
        raw
    };
    let combo = st.pending_binding.as_ref().expect("pending").combo.clone();
    drop(panel_pass(&ctx, &mut p, &mut st, raw(Vec::new())));
    drop(panel_pass(&ctx, &mut p, &mut st, raw(Vec::new())));
    assert_eq!(next_owner(&ctx, &st), Some(conflict_instance(&st)));
    let before = st.draft.as_ref().expect("draft").keybindings.clone();
    st.active_tab = SettingsTab::Keybindings;
    let mut closed_after_first = None;
    let mut events = vec![escape_key()];
    let owner = next_owner(&ctx, &st);
    st.popups.raw_pass_keys(&ctx, owner, &mut events);
    let mut raws = Vec::new();
    let mut out = ctx.run_pass(raw(events), |ctx| {
        raws.push(ctx.input(|i| i.raw.events.len()));
        if raws.len() == 2 {
            closed_after_first = Some((
                st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID),
                st.pending_binding.is_some(),
            ));
        }
        let action = draw_settings_panel(
            ctx,
            SettingsPanelCtx {
                settings: &mut p.settings,
                ui_state: &mut st,
                captured_double_tap: &mut p.tap,
                file_format: &p.formats,
                file_handler: &p.handlers,
            },
        );
        assert_eq!(action, None);
    });
    out.textures_delta.clear();
    assert_eq!(out.platform_output.num_completed_passes, 2);
    assert_eq!(
        raws,
        vec![0, 0],
        "창이 넘긴 Esc 는 패스 입력에 없다(키 주인 본문을 그리는 동안만 넣는다)"
    );
    assert_eq!(
        closed_after_first,
        Some((false, false)),
        "첫 패스 뒤 닫히고 대기가 빈다"
    );
    assert!(!st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
    assert!(st.pending_binding.is_none());
    assert_eq!(
        st.draft.as_ref().expect("draft").keybindings,
        before,
        "적용하지 않았다"
    );
    assert!(!applied(&st, &combo));
}

/// T-4a3-K3h: Given 키 주인 충돌 질문, When 적용 버튼 누름 다음 패스에 [적용 버튼 위 뗌, bare Esc] 를 Super 가 눌린 채
/// 그리면, Then 본문이 적용 표지를 세우고 Esc 를 소비해 그 패스에 닫히지 않으며, 다음 패스에 바인딩이 적용된다.
#[cfg(not(target_os = "macos"))]
#[test]
fn an_apply_click_and_a_bare_escape_apply_even_if_super_is_down_at_render() {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    let (combo, out) = conflict_shown(&ctx, &mut p, &mut st);
    let apply = text_rect_in(&out, t("settings.keybindings.conflict_apply")).center();
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![egui::Event::PointerMoved(apply)]),
    ));
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![button_event(apply, true)]),
    ));
    tasty_key_match::note_modifiers(&ctx, winit::keyboard::ModifiersState::SUPER);
    assert!(
        tasty_key_match::super_held(&ctx),
        "뗌 패스 render 시점에 Super 가 눌려 있다"
    );
    drop(entered_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![button_event(apply, false), escape_key()]),
        true,
    ));
    assert!(st.conflict_accepted, "적용 표지가 섰다");
    assert!(
        st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID),
        "그 패스에 닫히지 않는다"
    );
    assert!(st.pending_binding.is_some());
    tasty_key_match::note_modifiers(&ctx, winit::keyboard::ModifiersState::empty());
    drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
    assert!(applied(&st, &combo), "다음 패스에 적용된다");
}

/// T-4a3-21y2: Given 키 주인 충돌 질문, When 한 패스 [적용 버튼 누름·뗌, bare Esc] 가 오면, Then 다음 패스에 바인딩이
/// 적용되고 충돌 질문이 닫히며 대기 단축키는 적용 갈래가 비웠다.
#[test]
fn the_apply_button_wins_over_escape_in_the_same_pass() {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    let (combo, out) = conflict_shown(&ctx, &mut p, &mut st);
    let apply = text_rect_in(&out, t("settings.keybindings.conflict_apply")).center();
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![egui::Event::PointerMoved(apply)]),
    ));
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![
            button_event(apply, true),
            button_event(apply, false),
            escape_key(),
        ]),
    ));
    drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
    assert!(applied(&st, &combo), "바인딩이 적용된다");
    assert!(!st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID));
    assert!(st.pending_binding.is_none());
}

/// T-4a3-21y3: Given 키 주인 충돌 질문, When 한 패스에 Y·Enter 뒤 bare Esc 가 함께 오면, Then 다음 패스에
/// 바인딩이 적용되고 닫히며 Esc 패스에 대기 단축키가 비지 않는다. [Esc, Y] 는 창 사건 입구에서 Esc 몫이 나뉘므로
/// 한 패스로 오지 않는다(`escape_then_yes_on_the_conflict_question_applies_nothing`). 연속 [Y], [Y] 는 한 번만 적용한다. 제목줄 닫기
/// 버튼 누름과 Y 가 한 패스에 오면 닫히고 대기와 적용 표지가 모두 비며, 남은 표지가 새 대기를 적용하지 않는다.
#[test]
fn a_yes_key_and_escape_in_one_pass_apply_the_binding() {
    let yes = || key_event(egui::Key::Y, egui::Modifiers::NONE);
    let enter = || key_event(egui::Key::Enter, egui::Modifiers::NONE);
    for (name, events) in [
        ("Y, Esc", vec![yes(), escape_key()]),
        ("Enter, Esc", vec![enter(), escape_key()]),
    ] {
        let (mut p, mut st) = conflicting_panel();
        let ctx = tasty_egui_theme::new_context();
        let (combo, _) = conflict_shown(&ctx, &mut p, &mut st);
        drop(panel_pass(&ctx, &mut p, &mut st, keys_input(events)));
        assert!(
            st.pending_binding.is_some(),
            "{name}: Esc 패스에 대기가 남는다"
        );
        drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
        assert!(applied(&st, &combo), "{name}: 다음 패스에 적용된다");
        assert!(
            !st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID),
            "{name}: 닫힌다"
        );
    }

    // 연속 [Y], [Y]: 둘째 패스가 첫 표지를 적용하고 충돌 질문을 닫아 둘째 Y 는 읽히지 않는다.
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    let (combo, _) = conflict_shown(&ctx, &mut p, &mut st);
    drop(panel_pass(&ctx, &mut p, &mut st, keys_input(vec![yes()])));
    drop(panel_pass(&ctx, &mut p, &mut st, keys_input(vec![yes()])));
    assert!(!st.conflict_accepted, "둘째 패스 뒤 적용 표지가 없다");
    assert!(applied(&st, &combo));
    let once = st.draft.as_ref().expect("draft").keybindings.clone();
    drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
    assert_eq!(
        st.draft.as_ref().expect("draft").keybindings,
        once,
        "한 번만 바뀐다"
    );

    // [제목줄 닫기 누름, Y]: 닫기가 대기와 표지를 지운다. 새 대기는 남은 표지로 적용되지 않는다.
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    let (combo, _) = conflict_shown(&ctx, &mut p, &mut st);
    let pending = st.pending_binding.clone();
    let close = st
        .popups
        .instance(conflict_instance(&st))
        .expect("conflict")
        .close_btn_rect()
        .center();
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![egui::Event::PointerMoved(close)]),
    ));
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![button_event(close, true), yes()]),
    ));
    assert!(
        !st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID),
        "닫기 누름에 닫힌다"
    );
    assert!(st.pending_binding.is_none());
    assert!(!st.conflict_accepted, "적용 표지가 남지 않는다");
    let before = st.draft.as_ref().expect("draft").keybindings.clone();
    st.pending_binding = pending;
    drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
    drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
    assert!(
        st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID),
        "다시 연 질문은 열린 채다"
    );
    assert_eq!(st.draft.as_ref().expect("draft").keybindings, before);
    assert!(!applied(&st, &combo), "새 대기는 적용되지 않는다");
}

/// 대기 단축키가 없는 설정 창.
fn plain_panel() -> (Panel, SettingsUiState) {
    let (p, mut st) = conflicting_panel();
    st.pending_binding = None;
    (p, st)
}

fn chooser_instance(st: &SettingsUiState) -> PopupInstanceId {
    st.popups
        .instances_of(FILE_PICKER_POPUP_ID)
        .next()
        .expect("chooser")
        .instance
}

/// 설정 창 선택기(폴더 모드)를 `start` 에서 열고 두 패스 그려 W1 키 주인임을 단정한다. 마지막 출력을 돌려준다.
fn chooser_shown(
    ctx: &egui::Context,
    p: &mut Panel,
    st: &mut SettingsUiState,
    start: Option<std::path::PathBuf>,
) -> egui::FullOutput {
    st.open_file_chooser_at(
        CONSUMER,
        file_chooser::FileChooserMode::Folder,
        Vec::new(),
        None,
        start,
    );
    drop(panel_pass(ctx, p, st, screen_input()));
    let out = panel_pass(ctx, p, st, screen_input());
    assert_eq!(
        next_owner(ctx, st),
        Some(chooser_instance(st)),
        "W1 키 주인이 선택기다"
    );
    out
}

/// T-4a3-21w: Given 설정 창 선택기의 숨은 경로 메뉴가 열려 있을 때, When Esc 가 오면, Then 메뉴만 닫히고 선택기는 열린
/// 채이며 취소 결과가 없다.
#[test]
fn escape_closes_only_the_hidden_crumbs_menu() {
    let root = tempfile::tempdir().expect("임시 폴더");
    let mut deep = root.path().to_path_buf();
    for i in 0..40 {
        deep.push(format!("d{i:02}"));
    }
    std::fs::create_dir_all(&deep).expect("깊은 폴더");
    let (mut p, mut st) = plain_panel();
    let ctx = tasty_egui_theme::new_context();
    let out = chooser_shown(&ctx, &mut p, &mut st, Some(deep));
    let crumbs = text_rect_in(&out, "…").center();
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![egui::Event::PointerMoved(crumbs)]),
    ));
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![button_event(crumbs, true)]),
    ));
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![button_event(crumbs, false)]),
    ));
    drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
    assert!(egui::Popup::is_any_open(&ctx), "경로 메뉴가 열렸다");
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![escape_key()]),
    ));
    assert!(!egui::Popup::is_any_open(&ctx), "메뉴가 닫힌다");
    assert!(
        st.popups.is_open(FILE_PICKER_POPUP_ID),
        "선택기는 열린 채다"
    );
    assert_eq!(
        st.file_chooser.take_outcome(CONSUMER),
        None,
        "취소하지 않았다"
    );
}

/// Given 설정 창 선택기의 숨은 경로 메뉴가 열려 있을 때, When 별도 창 사건 입구로 Esc 가 와서 메뉴를 닫고 다음 묶음에
/// Esc 가 또 오면, Then 뒤 Esc 는 선택기가 받아 선택기가 닫히고 취소 결과를 남긴다.
#[test]
fn a_later_escape_after_the_crumbs_menu_closes_the_chooser() {
    let root = tempfile::tempdir().expect("임시 폴더");
    let mut deep = root.path().to_path_buf();
    for i in 0..40 {
        deep.push(format!("d{i:02}"));
    }
    std::fs::create_dir_all(&deep).expect("깊은 폴더");
    let (mut p, mut st) = plain_panel();
    let mut h = crate::view::window_input::tests::Harness::new();
    st.open_file_chooser_at(
        CONSUMER,
        file_chooser::FileChooserMode::Folder,
        Vec::new(),
        None,
        Some(deep),
    );
    drop(drain_settings(&mut h, &mut p, &mut st));
    let out = drain_settings(&mut h, &mut p, &mut st);
    let crumbs = text_rect_in(&out, "…").center();
    h.click(&mut st, crumbs);
    drop(drain_settings(&mut h, &mut p, &mut st));
    assert!(egui::Popup::is_any_open(&h.ctx), "경로 메뉴가 열렸다");
    h.key(&mut st, egui::Key::Escape, None);
    drop(drain_settings(&mut h, &mut p, &mut st));
    assert!(!egui::Popup::is_any_open(&h.ctx), "메뉴가 닫힌다");
    assert!(
        st.popups.is_open(FILE_PICKER_POPUP_ID),
        "선택기는 열린 채다"
    );
    h.key(&mut st, egui::Key::Escape, None);
    drop(drain_settings(&mut h, &mut p, &mut st));
    assert!(
        !st.popups.is_open(FILE_PICKER_POPUP_ID),
        "뒤 Esc 가 선택기를 닫는다"
    );
    assert_eq!(
        st.file_chooser.take_outcome(CONSUMER),
        Some(file_chooser::FileChooserOutcome::Cancelled)
    );
}

/// Given 설정 창 선택기의 숨은 경로 메뉴가 열려 있을 때, When 별도 창 사건 입구로 그리기 전에 수식키 없는 Esc 가 두 번
/// 한 묶음으로 오면, Then 첫 Esc 몫은 메뉴만 닫고 둘째 Esc 몫은 선택기 본체를 닫아 취소 결과를 남긴다.
#[test]
fn two_escapes_in_one_batch_close_the_crumbs_menu_then_the_chooser() {
    let root = tempfile::tempdir().expect("임시 폴더");
    let mut deep = root.path().to_path_buf();
    for i in 0..40 {
        deep.push(format!("d{i:02}"));
    }
    std::fs::create_dir_all(&deep).expect("깊은 폴더");
    let (mut p, mut st) = plain_panel();
    let mut h = crate::view::window_input::tests::Harness::new();
    st.open_file_chooser_at(
        CONSUMER,
        file_chooser::FileChooserMode::Folder,
        Vec::new(),
        None,
        Some(deep),
    );
    drop(drain_settings(&mut h, &mut p, &mut st));
    let out = drain_settings(&mut h, &mut p, &mut st);
    let crumbs = text_rect_in(&out, "…").center();
    h.click(&mut st, crumbs);
    drop(drain_settings(&mut h, &mut p, &mut st));
    assert!(egui::Popup::is_any_open(&h.ctx), "경로 메뉴가 열렸다");
    h.key(&mut st, egui::Key::Escape, None);
    h.key(&mut st, egui::Key::Escape, None);
    drop(drain_settings(&mut h, &mut p, &mut st));
    assert!(!egui::Popup::is_any_open(&h.ctx), "메뉴가 닫힌다");
    assert!(
        !st.popups.is_open(FILE_PICKER_POPUP_ID),
        "둘째 Esc 가 선택기를 닫는다"
    );
    assert_eq!(
        st.file_chooser.take_outcome(CONSUMER),
        Some(file_chooser::FileChooserOutcome::Cancelled)
    );
}

/// T-4a3-21x: Given 설정 창 선택기가 W1 키 주인이고 선택기 자식이 아닌 egui 팝업 id 가 열려 있을 때(그 패스에 그리지
/// 않는다), When Esc 가 오면, Then 그 id 는 열린 채이고 선택기는 자기 자식만 세어 닫히며 취소 결과를 남긴다.
#[test]
fn escape_with_another_window_dropdown_open() {
    let (mut p, mut st) = plain_panel();
    let ctx = tasty_egui_theme::new_context();
    chooser_shown(&ctx, &mut p, &mut st, None);
    let other = egui::Id::unique("settings_other_dropdown_fixture");
    egui::Popup::open_id(&ctx, other);
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![escape_key()]),
    ));
    assert!(
        egui::Popup::is_id_open(&ctx, other),
        "픽스처 id 는 열린 채다"
    );
    assert!(!st.popups.is_open(FILE_PICKER_POPUP_ID), "선택기가 닫힌다");
    assert_eq!(
        st.file_chooser.take_outcome(CONSUMER),
        Some(file_chooser::FileChooserOutcome::Cancelled)
    );
}

/// T-4a3-21y1: Given 설정 창 선택기(디렉토리를 아직 읽지 않아 확정할 수 없다), When 확정 버튼 누름 다음 패스에
/// [확정 버튼 뗌, bare Esc] 가 오면, Then 확정은 생기지 않고 Esc 는 선언대로 중앙 단계가 닫아 결과는 취소다. 사건
/// 순서에 따른 확정·취소는 `escape_then_confirm_click_cancels_the_chooser`·`confirm_click_then_escape_picks_the_file`
/// 가 별도 창 사건 입구로 잰다.
#[test]
fn escape_and_a_confirm_click_in_one_pass_cancel_the_chooser() {
    let (mut p, mut st) = plain_panel();
    let ctx = tasty_egui_theme::new_context();
    let out = chooser_shown(&ctx, &mut p, &mut st, None);
    let confirm = text_rect_in(&out, t("picker.folder.confirm")).center();
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![egui::Event::PointerMoved(confirm)]),
    ));
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![button_event(confirm, true)]),
    ));
    drop(panel_pass(
        &ctx,
        &mut p,
        &mut st,
        keys_input(vec![button_event(confirm, false), escape_key()]),
    ));
    assert_eq!(
        st.file_chooser.take_outcome(CONSUMER),
        Some(file_chooser::FileChooserOutcome::Cancelled)
    );
}

/// 키 주인 충돌 질문에 `held` 를 붙인 `key` 한 패스와 빈 패스를 넣는다. (적용됐는지, 열린 채인지, 대기가 남았는지).
fn conflict_after_key(
    key: egui::Key,
    held: Option<crate::adapters::ui::popup::key_input::window_input_test_support::Held>,
) -> (bool, bool, bool) {
    let (mut p, mut st) = conflicting_panel();
    let ctx = tasty_egui_theme::new_context();
    let (combo, _) = conflict_shown(&ctx, &mut p, &mut st);
    let press = crate::adapters::ui::popup::key_input::window_input_test_support::held_press(
        &ctx, key, held,
    );
    drop(panel_pass(&ctx, &mut p, &mut st, keys_input(vec![press])));
    drop(panel_pass(&ctx, &mut p, &mut st, screen_input()));
    (
        applied(&st, &combo),
        st.popups.is_open(KEYBINDING_CONFLICT_POPUP_ID),
        st.pending_binding.is_some(),
    )
}

/// T-9a: Given 키 주인 충돌 질문, When 수식키 없는 Enter·Y 를 누르면, Then 적용하고 닫는다. 수식키 없는 N 은 적용하지
/// 않고 닫는다.
#[test]
fn bare_enter_y_and_n_answer_the_conflict() {
    for key in [egui::Key::Enter, egui::Key::Y] {
        assert_eq!(
            conflict_after_key(key, None),
            (true, false, false),
            "{key:?}"
        );
    }
    assert_eq!(
        conflict_after_key(egui::Key::N, None),
        (false, false, false)
    );
}

/// T-9a: Given 키 주인 충돌 질문, When Shift·Ctrl·Alt·Cmd(비-macOS Super)+Enter·Y·N 을 누르면, Then 질문과 대기가
/// 그대로다.
#[test]
fn modified_enter_y_and_n_are_ignored_by_the_conflict() {
    use crate::adapters::ui::popup::key_input::window_input_test_support::Held;
    for held in Held::ALL {
        for key in [egui::Key::Enter, egui::Key::Y, egui::Key::N] {
            assert_eq!(
                conflict_after_key(key, Some(held)),
                (false, true, true),
                "{held:?} {key:?}"
            );
        }
    }
}

/// 별도 창 사건 입구 하네스의 패스 하나: 창 위젯(`outside`)을 그린 뒤 설정 창 관리자의 chooser 를 그린다. 이 패스에
/// chooser 가 키 주인이었는지와 출력을 돌려준다.
fn chooser_pass(
    h: &mut crate::view::window_input::tests::Harness,
    st: &mut SettingsUiState,
    outside: &mut dyn FnMut(&mut egui::Ui),
) -> (bool, egui::FullOutput) {
    let th = crate::theme::theme();
    let mut owned = false;
    let mut out = h.run_pass(st, |ctx, pass| {
        let st = &mut *pass.state;
        st.popups.window_widget_takes_keys(ctx);
        ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui, |ui| outside(ui)));
        let chooser = &mut st.file_chooser;
        let closed = st.popups.draw_view_local(ctx, &mut |cx, ui, owns_keys| {
            if cx.id != FILE_PICKER_POPUP_ID {
                return false;
            }
            owned |= owns_keys;
            // 제품(`settings::ui`)과 같이 숨은 경로 메뉴를 선택기 인스턴스의 자식 팝업으로 보고한다.
            let drawn = chooser.draw(ui, &th, &mut cx.keys);
            crate::adapters::ui::popup::kinds::file_picker::report_hidden_crumbs_menu(
                ui,
                cx.instance,
                drawn.child_menu,
            );
            drawn.done
        });
        assert!(closed.is_empty(), "the chooser stays open: {closed:?}");
    });
    out.textures_delta.clear();
    (owned, out)
}

/// T-F3-1: Given 설정 창 저장 모드 chooser 와 포커스를 준 창 위젯 입력칸(덮여서 포커스를 놓는다), When 별도
/// 창 사건 입구로 chooser 의 이름 입력칸을 누르면, Then 누름이 사건 시점에 포커스를 옮겨 그 패스부터 chooser 가 키
/// 주인이고, 누른 위젯이 이름 입력칸이며, 패스 끝 egui 포커스가 그 입력칸에 남는다. 뗀 다음 패스에도 그대로다.
#[test]
fn a_press_on_the_save_name_keeps_its_focus() {
    use crate::adapters::ui::popup::key_input::window_input_test_support::click_widget_at;
    let mut st = SettingsUiState::new();
    st.open_file_chooser(
        CONSUMER,
        file_chooser::FileChooserMode::Save {
            default_name: "kept-name.txt".into(),
        },
        Vec::new(),
        None,
    );
    assert!(st.popups.is_open(FILE_PICKER_POPUP_ID));
    let mut h = crate::view::window_input::tests::Harness::new();
    let ctx = h.ctx.clone();
    let outside_id = egui::Id::unique("f3-outside");
    let mut outside = outside_edit(outside_id);
    drop(chooser_pass(&mut h, &mut st, &mut outside));
    let (_, out) = chooser_pass(&mut h, &mut st, &mut outside);
    let name = text_rect_in(&out, "kept-name.txt").center();
    let name_id = click_widget_at(&ctx, name).expect("이름 입력칸");
    ctx.memory_mut(|m| m.request_focus(outside_id));
    drop(chooser_pass(&mut h, &mut st, &mut outside));
    assert_eq!(
        focused(&ctx),
        None,
        "덮인 창 위젯은 창 하한 아래라 포커스를 놓는다"
    );
    assert!(
        next_owner(&ctx, &st).is_some(),
        "창을 덮은 chooser 가 누르기 전부터 키 주인이다"
    );

    h.press(&mut st, name);
    let (owned, _) = chooser_pass(&mut h, &mut st, &mut outside);
    assert!(owned, "누른 패스부터 chooser 가 키 주인이다");
    assert_eq!(
        focused(&ctx),
        Some(name_id),
        "누른 이름 입력칸이 패스 끝 포커스를 가진다"
    );
    assert!(
        egui::TextEdit::load_state(&ctx, name_id).is_some(),
        "포커스 위젯은 텍스트 입력칸이다"
    );
    h.release(name);
    drop(chooser_pass(&mut h, &mut st, &mut outside));
    let (owned, _) = chooser_pass(&mut h, &mut st, &mut outside);
    assert!(owned, "뗀 뒤에도 chooser 가 키 주인이다");
    assert_eq!(
        focused(&ctx),
        Some(name_id),
        "이름 입력칸이 포커스를 지킨다"
    );
}

/// Given 별도 창(설정 창)에서 읽기를 끝낸 폴더 선택기가 키 주인일 때, When 별도 창 사건 입구로 Alt+Up 을 보낸
/// 뒤 확정을 누르면, Then 그 몫이 선택기에 결속돼 폴더 키맵이 부모 폴더로 올라가 부모 폴더를 고른다.
#[test]
fn alt_up_in_the_separate_folder_chooser_goes_to_the_parent() {
    let (mut p, mut st) = plain_panel();
    let mut h = crate::view::window_input::tests::Harness::new();
    // 만들지 않는 경로다(빈 읽기로 채운다). 동시 실행과 겹치지 않게 프로세스 번호를 붙인다.
    let start = std::env::temp_dir()
        .join_local(format!("tasty-folder-chooser-child-{}", std::process::id()));
    let parent = start.parent().expect("부모 폴더").to_path_buf();
    drop(loaded_chooser(&mut h, &mut p, &mut st, start));
    h.key_with(&mut st, egui::Key::ArrowUp, egui::Modifiers::ALT, None);
    drop(drain_settings(&mut h, &mut p, &mut st));
    st.file_chooser.read_empty_for_test();
    drop(drain_settings(&mut h, &mut p, &mut st));
    let out = drain_settings(&mut h, &mut p, &mut st);
    let confirm = text_rect_in(&out, t("picker.folder.confirm")).center();
    h.click(&mut st, confirm);
    drop(drain_settings(&mut h, &mut p, &mut st));
    assert_eq!(
        st.file_chooser.take_outcome(CONSUMER),
        Some(file_chooser::FileChooserOutcome::Confirmed(vec![
            parent.to_string_lossy().into_owned()
        ])),
        "Alt+Up 이 부모 폴더로 올라간다"
    );
}

#[path = "covered_focus_tests.rs"]
mod covered_focus;

/// X4 실제 선택기 준비: 설정 창 선택기(깊은 폴더)를 열고 숨은 경로 메뉴(선택기 인스턴스의 등록 자식)를 펼쳐, 메뉴에만
/// 있는 행에 egui 포커스를 둔다. 임시 폴더와 그 행 위젯을 돌려준다.
fn chooser_with_a_focused_crumb(
    h: &mut crate::view::window_input::tests::Harness,
    st: &mut SettingsUiState,
    outside: &mut dyn FnMut(&mut egui::Ui),
) -> (tempfile::TempDir, egui::Id) {
    chooser_with_a_crumb_focused_by(h, st, outside, false)
}

/// `chooser_with_a_focused_crumb` 와 같고, `reverse` 면 메뉴 행 포커스를 직접 주지 않고 Shift+Tab 역방향 탐색으로
/// 숨은 경로 행에 닿을 때까지 옮긴다.
fn chooser_with_a_crumb_focused_by(
    h: &mut crate::view::window_input::tests::Harness,
    st: &mut SettingsUiState,
    outside: &mut dyn FnMut(&mut egui::Ui),
    reverse: bool,
) -> (tempfile::TempDir, egui::Id) {
    use crate::adapters::ui::popup::key_input::window_input_test_support::{
        click_widget_at, painted_at, painted_texts,
    };
    let root = tempfile::tempdir().expect("임시 폴더");
    let mut deep = root.path().to_path_buf();
    for i in 0..40 {
        deep.push(format!("d{i:02}"));
    }
    std::fs::create_dir_all(&deep).expect("깊은 폴더");
    st.open_file_chooser_at(
        CONSUMER,
        file_chooser::FileChooserMode::Folder,
        Vec::new(),
        None,
        Some(deep),
    );
    st.file_chooser.read_empty_for_test();
    let ctx = h.ctx.clone();
    drop(chooser_pass(h, st, outside));
    let (_, shown) = chooser_pass(h, st, outside);
    let before: Vec<String> = painted_texts(&shown).into_iter().map(|(s, _)| s).collect();
    let crumbs = text_rect_in(&shown, "…").center();
    h.click(st, crumbs);
    let mut menu = shown;
    for _ in 0..3 {
        menu = chooser_pass(h, st, outside).1;
    }
    assert!(egui::Popup::is_any_open(&ctx), "경로 메뉴가 열렸다");
    let texts = painted_texts(&menu);
    let hidden: Vec<egui::Id> = (0..40)
        .map(|i| format!("d{i:02}"))
        .filter(|l| !before.contains(l))
        .filter_map(|l| painted_at(&texts, &l))
        .filter_map(|rect| click_widget_at(&ctx, rect.center()))
        .collect();
    let row = *hidden.first().expect("메뉴에만 있는 숨은 경로 행");
    if !reverse {
        ctx.memory_mut(|m| m.request_focus(row));
        drop(chooser_pass(h, st, outside));
        assert_eq!(focused(&ctx), Some(row), "메뉴 행이 포커스를 가진다");
        return (root, row);
    }
    for _ in 0..80 {
        h.key_with(st, egui::Key::Tab, egui::Modifiers::SHIFT, None);
        drop(chooser_pass(h, st, outside));
        if let Some(row) = focused(&ctx).filter(|id| hidden.contains(id)) {
            assert!(egui::Popup::is_any_open(&ctx), "경로 메뉴가 열려 있다");
            return (root, row);
        }
    }
    panic!("Shift+Tab 이 숨은 경로 행에 닿지 않았다");
}

/// 선택기 없이 창 위젯과 남은 팝업만 그리는 한 패스. 위젯 탐색 전(패스 첫머리)의 egui 포커스를 `at_widgets` 에 적는다.
fn window_pass_after_close(
    h: &mut crate::view::window_input::tests::Harness,
    st: &mut SettingsUiState,
    outside: &mut dyn FnMut(&mut egui::Ui),
    at_widgets: &mut Vec<Option<egui::Id>>,
) {
    h.run_pass(st, |ctx, pass| {
        at_widgets.push(ctx.memory(|m| m.focused()));
        let st = &mut *pass.state;
        st.popups.window_widget_takes_keys(ctx);
        ctx.root_ui(|root_ui| egui::CentralPanel::default().show(root_ui, |ui| outside(ui)));
        drop(st.popups.draw_view_local(ctx, &mut |_, _, _| false));
    })
    .textures_delta
    .clear();
}

/// X4 실제 선택기: Given 설정 창 선택기의 숨은 경로 메뉴 행에 egui 포커스가 있다, When 그리기 전에 선택기를 닫고 선행
/// 빈 패스 없이 Tab 을 보내면, Then 그 패스의 위젯(창 위젯 입력칸)을 그리는 때 이미 닫힌 행의 포커스가 없다.
#[test]
fn closing_the_chooser_before_drawing_releases_the_focus_in_its_hidden_crumbs_menu() {
    let mut st = SettingsUiState::new();
    let mut h = crate::view::window_input::tests::Harness::new();
    let mut outside = outside_edit(egui::Id::unique("x4-outside"));
    let (_root, row) = chooser_with_a_focused_crumb(&mut h, &mut st, &mut outside);

    st.popups.close_instance(
        chooser_instance(&st),
        crate::adapters::ui::popup::PopupCloseReason::Command,
    );
    h.key(&mut st, egui::Key::Tab, None);
    let mut at_widgets = Vec::new();
    window_pass_after_close(&mut h, &mut st, &mut outside, &mut at_widgets);
    assert!(!at_widgets.is_empty(), "패스를 그렸다");
    assert!(
        at_widgets.iter().all(Option::is_none),
        "닫힌 메뉴 행의 포커스가 위젯 탐색 전에 풀린다: {at_widgets:?} (행 {row:?})"
    );
}

/// X4·X7 실제 선택기: Given 설정 창 선택기의 숨은 경로 메뉴 행에 egui 포커스가 있다, When 그리기 전에 선택기를 닫고
/// 선행 빈 패스 없이 Tab 을 한 번 보내면, Then 그 Tab 이 창 위젯 입력칸으로 간다. 닫힌 선택기가 지난 패스에 등록한
/// 창 하한은 그 패스 첫머리에 내려간다(`PopupManager::release_closed_focus`). 대조: 선택기가 열린 채 같은 Tab 은
/// 하한에 막혀 창 위젯으로 가지 않는다.
#[test]
fn the_first_tab_after_closing_the_chooser_with_a_focused_crumb_moves_in_the_window() {
    let outside_id = egui::Id::unique("x7-outside");
    // 대조: 열린 선택기
    let mut st = SettingsUiState::new();
    let mut h = crate::view::window_input::tests::Harness::new();
    let mut outside = outside_edit(outside_id);
    let (_root, _) = chooser_with_a_focused_crumb(&mut h, &mut st, &mut outside);
    h.key(&mut st, egui::Key::Tab, None);
    drop(chooser_pass(&mut h, &mut st, &mut outside));
    assert_ne!(
        focused(&h.ctx),
        Some(outside_id),
        "열린 선택기의 하한이 창 위젯 Tab 을 막는다"
    );
    // 닫은 뒤 첫 Tab
    let mut st = SettingsUiState::new();
    let mut h = crate::view::window_input::tests::Harness::new();
    let mut outside = outside_edit(outside_id);
    let (_root, _) = chooser_with_a_focused_crumb(&mut h, &mut st, &mut outside);
    st.popups.close_instance(
        chooser_instance(&st),
        crate::adapters::ui::popup::PopupCloseReason::Command,
    );
    h.key(&mut st, egui::Key::Tab, None);
    window_pass_after_close(&mut h, &mut st, &mut outside, &mut Vec::new());
    assert_eq!(
        focused(&h.ctx),
        Some(outside_id),
        "닫은 뒤 첫 Tab 이 창 위젯으로 간다"
    );
}

/// E1 역방향 대조: Given 설정 창 선택기의 숨은 경로 메뉴 행이 Shift+Tab 역방향 탐색으로 egui 포커스를 얻었다, When
/// 그리기 전에 선택기를 닫고 Tab 을 한 번 보내면, Then 그 Tab 이 창 위젯 입력칸으로 간다(닫힌 선택기의 하한이 그 패스
/// 첫머리에 내려간다, `PopupManager::release_closed_focus`).
#[test]
fn the_first_tab_after_closing_the_chooser_with_a_crumb_reached_by_shift_tab_moves_in_the_window() {
    let outside_id = egui::Id::unique("e1-outside");
    let mut st = SettingsUiState::new();
    let mut h = crate::view::window_input::tests::Harness::new();
    let mut outside = outside_edit(outside_id);
    let (_root, _) = chooser_with_a_crumb_focused_by(&mut h, &mut st, &mut outside, true);
    st.popups.close_instance(
        chooser_instance(&st),
        crate::adapters::ui::popup::PopupCloseReason::Command,
    );
    h.key(&mut st, egui::Key::Tab, None);
    window_pass_after_close(&mut h, &mut st, &mut outside, &mut Vec::new());
    assert_eq!(
        focused(&h.ctx),
        Some(outside_id),
        "닫은 뒤 첫 Tab 이 창 위젯으로 간다"
    );
}
