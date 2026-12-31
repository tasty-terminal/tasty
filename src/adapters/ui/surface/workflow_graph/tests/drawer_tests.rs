//! 상세(Drawer)에서 나온 조작이 그래프 상태와 반환값에 닿는지 headless egui로 확인한다.
//! 의존성 행을 누르면 선택이 그 노드로 옮겨 가고, 입력 대기 세션 열기는 그 surface id를 돌려준다.

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use tasty_model::WorkflowDirection;

use super::model::{NodePhase, WorkflowStatus, fixtures::chain};
use super::view::WorkflowGraphView;
use super::{WorkflowChrome, WorkflowTarget, draw_workflow_graph};

const SESSION_SURFACE: u32 = 42;

/// `upstream` → `waiter` 두 노드. `waiter`는 agent 세션의 입력을 기다린다.
fn view_with_waiter_selected() -> WorkflowGraphView {
    let mut data = chain(
        "drawer",
        &[
            ("upstream", WorkflowStatus::Succeeded),
            ("waiter", WorkflowStatus::Running),
        ],
    );
    data.current.as_mut().unwrap().nodes[1].phase = Some(NodePhase::AwaitingInput {
        provider: "claude".to_string(),
        surface_id: Some(SESSION_SURFACE),
        since: 0,
    });
    let mut view = WorkflowGraphView::default();
    view.source.data = Some(data);
    view.canvas.selected = Some("waiter".to_string());
    view
}

fn raw(events: Vec<Event>) -> RawInput {
    RawInput {
        // 상세가 오른쪽 패널로 놓이는 넓은 화면.
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
        focused: true,
        events,
        ..Default::default()
    }
}

fn button(p: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    }
}

/// 한 프레임을 그리고 상세 조작과 그려진 글자의 위치를 돌려준다.
fn action_frame(
    ctx: &egui::Context,
    view: &mut WorkflowGraphView,
    events: Vec<Event>,
) -> (Option<super::WorkflowAction>, Vec<(String, Rect)>) {
    let mut workflow_id = None;
    let mut direction = WorkflowDirection::LeftRight;
    let mut opened = None;
    let mut out = ctx.run_pass(raw(events), |c| {
        c.root_ui(|root_ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(root_ui, |ui| {
                    let target = WorkflowTarget {
                        workflow_id: &mut workflow_id,
                        direction: &mut direction,
                    };
                    opened = draw_workflow_graph(
                        ui,
                        target,
                        view,
                        WorkflowChrome::Surface { bed_focused: true },
                    );
                })
        });
    });
    out.textures_delta.clear();
    let texts = out
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => Some((
                text.galley.text().to_owned(),
                text.galley.rect.translate(text.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect();
    (opened, texts)
}

fn frame(
    ctx: &egui::Context,
    view: &mut WorkflowGraphView,
    events: Vec<Event>,
) -> (Option<u32>, Vec<(String, Rect)>) {
    let (opened, texts) = action_frame(ctx, view, events);
    (
        opened.and_then(|a| match a {
            super::WorkflowAction::OpenSession(id) => Some(id),
            super::WorkflowAction::Answer(_) => None,
        }),
        texts,
    )
}

/// 화면에 그려진 글자 중 `text`와 같은 것의 가운데.
fn center_of(texts: &[(String, Rect)], text: &str) -> Pos2 {
    texts
        .iter()
        .find(|(t, _)| t == text)
        .unwrap_or_else(|| panic!("{text:?} 가 그려지지 않았다: {texts:?}"))
        .1
        .center()
}

/// 누르고 떼는 세 프레임. 마지막 프레임의 세션 열기 결과를 돌려준다.
fn click(ctx: &egui::Context, view: &mut WorkflowGraphView, at: Pos2) -> Option<u32> {
    frame(ctx, view, vec![Event::PointerMoved(at)]);
    frame(ctx, view, vec![button(at, true)]);
    frame(ctx, view, vec![button(at, false)]).0
}

/// 남긴 출력과 버린 양을 가진 노드의 상세에 그려진 글.
fn output_texts(tail: Option<&str>, dropped: Option<u64>) -> Vec<String> {
    crate::i18n::init("en");
    let mut data = chain("drawer", &[("build", WorkflowStatus::Succeeded)]);
    let node = &mut data.current.as_mut().unwrap().nodes[0];
    node.output_tail = tail.map(str::to_string);
    node.output_dropped = dropped;
    let mut view = WorkflowGraphView::default();
    view.source.data = Some(data);
    view.canvas.selected = Some("build".to_string());
    let ctx = tasty_egui_theme::new_context();
    // 로더가 없으면 아이콘 자리에 대체 글자가 그려진다.
    egui_extras::install_image_loaders(&ctx);
    let (_, texts) = frame(&ctx, &mut view, Vec::new());
    texts.into_iter().map(|(text, _)| text).collect()
}

const SOME_DROPPED: &str = "Some output (1.2 MiB total) was dropped.";
const ALL_DROPPED: &str = "All output (1.2 MiB) was dropped.";
const DROPPED: u64 = 1_258_291;

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|t| t == text)
}

#[test]
fn the_detail_says_how_much_output_was_dropped() {
    let cut = output_texts(Some("the end"), Some(DROPPED));
    assert!(has(&cut, "Output") && has(&cut, SOME_DROPPED) && has(&cut, "the end"));
    assert!(!has(&cut, ALL_DROPPED));

    let whole = output_texts(Some("the end"), None);
    assert!(has(&whole, "Output") && has(&whole, "the end"));
    assert!(!whole.iter().any(|text| text.contains("dropped")));
}

#[test]
fn output_that_was_dropped_whole_still_has_its_block() {
    let texts = output_texts(None, Some(DROPPED));
    let header = texts.iter().position(|t| t == "Output").expect("header");
    assert_eq!(texts[header + 1..], [ALL_DROPPED], "no log below the line");

    let silent = output_texts(None, None);
    assert!(!has(&silent, "Output"));
}

#[test]
fn clicking_a_dependency_row_moves_the_selection_to_that_node() {
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut view = view_with_waiter_selected();
    let (_, texts) = frame(&ctx, &mut view, Vec::new());
    let row = format!("{}  upstream", WorkflowStatus::Succeeded.glyph());
    let at = center_of(&texts, &row);

    let opened = click(&ctx, &mut view, at);

    assert_eq!(view.canvas.selected.as_deref(), Some("upstream"));
    assert_eq!(opened, None, "의존성 행은 세션을 열지 않는다");
}

#[test]
fn opening_the_awaiting_session_returns_its_surface_id() {
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut view = view_with_waiter_selected();
    let (_, texts) = frame(&ctx, &mut view, Vec::new());
    center_of(&texts, crate::i18n::t("workflow.input.answer_in_session"));
    for key in ["workflow.input.send", "workflow.input.answer_with"] {
        assert!(!texts.iter().any(|(text, _)| text == crate::i18n::t(key)));
    }
    let at = center_of(&texts, crate::i18n::t("workflow.detail.open_session"));

    let opened = click(&ctx, &mut view, at);

    assert_eq!(opened, Some(SESSION_SURFACE));
    assert_eq!(
        view.canvas.selected.as_deref(),
        Some("waiter"),
        "세션 열기는 선택을 바꾸지 않는다"
    );
}

#[test]
fn the_drawer_owns_pointer_input_and_bare_escape_even_away_from_the_canvas() {
    crate::i18n::init("en");
    let ctx = tasty_egui_theme::new_context();
    let mut view = view_with_waiter_selected();
    let (_, labels) = frame(&ctx, &mut view, Vec::new());
    let drawer = center_of(&labels, "waiter");
    let inside = egui::pos2(
        raw(Vec::new()).screen_rect.unwrap().right() - 16.0,
        drawer.y + 80.0,
    );
    frame(&ctx, &mut view, vec![Event::PointerMoved(inside)]);
    let zoom = view.canvas.zoom;
    let offset = view.canvas.offset;
    frame(
        &ctx,
        &mut view,
        vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 80.0),
            modifiers: Modifiers::CTRL,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        }],
    );
    assert_eq!((view.canvas.zoom, view.canvas.offset), (zoom, offset));
    frame(
        &ctx,
        &mut view,
        vec![Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(view.canvas.selected.is_none());
    assert_eq!((view.canvas.zoom, view.canvas.offset), (zoom, offset));
}

fn waiter(view: &mut WorkflowGraphView) -> &mut super::model::WorkflowNodeData {
    &mut view
        .source
        .data
        .as_mut()
        .unwrap()
        .current
        .as_mut()
        .unwrap()
        .nodes[1]
}

fn question(choices: Vec<(String, Option<String>)>) -> WorkflowGraphView {
    use super::model::{InputWaitData, WaitFrom, WaitOwner};
    crate::i18n::init("en");
    let mut view = view_with_waiter_selected();
    let node = waiter(&mut view);
    node.command_kind = Some("human_input".into());
    node.phase = None;
    node.task_run = Some("task".into());
    node.wait = Some(InputWaitData {
        from: WaitFrom::Node,
        wait_id: "1.1".into(),
        owner: WaitOwner::User,
        handoff: None,
        prompt: "Ship?".into(),
        choices,
        since: 0,
        deadline_ms: None,
        answer_command: "answer".into(),
    });
    view
}

pub(crate) fn answer_view(focused: bool) -> WorkflowGraphView {
    let mut view = question(vec![]);
    let ctx = tasty_egui_theme::new_context();
    let (_, labels) = frame(&ctx, &mut view, vec![]);
    let field = center_of(&labels, crate::i18n::t("workflow.input.answer_placeholder"));
    if focused {
        click(&ctx, &mut view, field);
    }
    view
}

#[test]
fn closing_the_drawer_clears_answer_focus() {
    let mut view = answer_view(true);
    assert!(view.text_input_active());
    view.canvas.selected = None;
    frame(&tasty_egui_theme::new_context(), &mut view, vec![]);
    assert!(!view.text_input_active());
}

fn key(key: egui::Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn arrows_change_the_choice_and_enter_sends_the_optional_comment() {
    let mut view = question(vec![
        ("ship".into(), Some("Ship".into())),
        ("hold".into(), Some("Hold".into())),
    ]);
    let ctx = tasty_egui_theme::new_context();
    let (_, texts) = frame(&ctx, &mut view, vec![]);
    click(&ctx, &mut view, center_of(&texts, "Ship"));
    let (_, texts) = frame(&ctx, &mut view, vec![key(egui::Key::ArrowUp)]);
    click(
        &ctx,
        &mut view,
        center_of(&texts, crate::i18n::t("workflow.input.comment_placeholder")),
    );
    frame(&ctx, &mut view, vec![Event::Text("later".into())]);
    assert!(view.text_input_active());
    let (action, _) = action_frame(&ctx, &mut view, vec![key(egui::Key::Enter)]);
    let Some(super::WorkflowAction::Answer(intent)) = action else {
        panic!("choice")
    };
    let crate::intent::Intent::AnswerTaskQuestion {
        choice, comment, ..
    } = *intent
    else {
        panic!()
    };
    assert_eq!(choice.as_deref(), Some("hold"));
    assert_eq!(comment.as_deref(), Some("later"));
}

#[test]
fn enter_in_the_surface_answer_field_submits_and_keeps_the_receipt() {
    use crate::i18n::t;
    let ctx = tasty_egui_theme::new_context();
    let mut view = question(vec![]);
    let (_, texts) = frame(&ctx, &mut view, vec![]);
    click(
        &ctx,
        &mut view,
        center_of(&texts, t("workflow.input.answer_placeholder")),
    );
    frame(&ctx, &mut view, vec![Event::Text("go".into())]);
    let (action, _) = action_frame(&ctx, &mut view, vec![key(egui::Key::Enter)]);
    let Some(super::WorkflowAction::Answer(intent)) = action else {
        panic!("Enter must submit the text")
    };
    let crate::intent::Intent::AnswerTaskQuestion { text, reply, .. } = *intent else {
        panic!()
    };
    assert_eq!(text.as_deref(), Some("go"));
    reply.send(Ok(())).unwrap();
    let node = waiter(&mut view);
    node.status = WorkflowStatus::Succeeded;
    node.wait = None;
    node.output_tail = Some("go".into());
    let (_, texts) = frame(&ctx, &mut view, vec![]);
    center_of(&texts, "Answer sent · You");
    center_of(&texts, "go");
    assert!(
        !texts
            .iter()
            .any(|(text, _)| text == t("workflow.detail.output"))
    );
}
