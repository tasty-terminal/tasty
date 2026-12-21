//! 프레임 안 배치 확정(`prepare_redraw`의 앞부분)을 GPU 없이 같은 순서로 돈다: 배치 확정과 기본 격자 판정
//! (`settle_frame_grid`, `prepare_redraw`가 부르는 그 함수) → 무대 밖이면 PTY 격자 스윕. 창 1280×720 물리 px,
//! 배율 1, 셀 8×16, 보이는 워크스페이스 하나의 단일 pane·단일 터미널 surface다. 기본 격자는 배치의 작업 영역을
//! 셀로 나눈 값으로 낸다. `prepare_redraw` 안의 호출 순서와 halt 화면의 배치 확정은
//! 이 시험 밖이다.

use crate::app::frame::frame_effect::{FrameEffect, GeometryEffect};
use crate::model::{PhysicalPx, PhysicalRect};
use crate::settings::BarsSettings;
use crate::state::tests::test_state;

const W: f32 = 1280.0;
const H: f32 = 720.0;
const CW: f32 = 8.0;
const CH: f32 = 16.0;

/// 한 프레임에 나온 기하 효과.
#[derive(Debug, Default, PartialEq)]
struct Frame {
    /// 이번 프레임의 `DefaultGrid`(cols, rows). 낸 횟수만큼 담긴다.
    default_grids: Vec<(usize, usize)>,
    /// 터미널 surface의 PTY 격자(cols, rows). 무대 중에는 스윕하지 않아 없다.
    terminal: Option<(usize, usize)>,
    /// 이 프레임 렌더가 읽는 터미널 사각형의 x.
    terminal_x: f32,
}

fn terminal_rect(state: &crate::state::MainViewState) -> PhysicalRect {
    work_area(&state.bay_layout)
}

/// 창에서 `layout` 배치의 작업 영역(`terminal_rect_of`와 같은 계산).
fn work_area(layout: &tasty_bay_layout::BayLayout) -> PhysicalRect {
    crate::adapters::ui::chrome::bay::work_area(
        PhysicalPx(W),
        PhysicalPx(H),
        layout,
        crate::adapters::ui::titlebar::top_inset(1.0),
        crate::adapters::ui::status_bar_bottom_inset(1.0),
        1.0,
    )
}

fn grid_of(rect: PhysicalRect) -> (usize, usize) {
    (
        (rect.width.value() / CW).floor() as usize,
        (rect.height.value() / CH).floor() as usize,
    )
}

fn frame(
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    bars: &BarsSettings,
    rescaled: bool,
) -> Frame {
    frame_with(
        state,
        engine,
        &crate::adapters::ui::chrome::bay::with_bars(bars),
        rescaled,
    )
}

/// [`frame`]과 같고, 바 설정만이 아닌 설정 전체(UI 배율 포함)를 받는다.
fn frame_with(
    state: &mut crate::state::MainViewState,
    engine: &crate::runtime::engine::engine_read::EngineRead<'_>,
    settings: &crate::settings::Settings,
    rescaled: bool,
) -> Frame {
    state.take_pending_intents();
    state.settle_frame_grid(settings, rescaled, |layout| grid_of(work_area(layout)));
    if !state.fullscreen_stage_active() {
        state.resize_all(engine, terminal_rect(state), CW, CH, 1.0);
    }
    let mut out = Frame {
        terminal_x: terminal_rect(state).x.value(),
        ..Frame::default()
    };
    for intent in state.take_pending_intents() {
        match intent.body {
            crate::intent::Intent::Frame(FrameEffect::Geometry(GeometryEffect::DefaultGrid {
                cols,
                rows,
            })) => out.default_grids.push((cols, rows)),
            crate::intent::Intent::Frame(FrameEffect::Geometry(GeometryEffect::Resize {
                targets,
            })) => {
                out.terminal = targets.first().map(|(_, t)| (t.cols, t.rows));
            }
            _ => {}
        }
    }
    out
}

fn bars_with(width: &str) -> BarsSettings {
    let mut bars = BarsSettings::default();
    bars.left.width = width.to_string();
    bars.right.width = width.to_string();
    bars
}

/// 폭 단계를 medium에서 wide로 바꾼 프레임에 PTY 격자와 기본 격자가 새 배치를 따르고, 렌더 사각형도 같은 배치다.
#[test]
fn a_width_step_change_regrids_in_the_same_frame() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let engine = engine.read();
    let medium = bars_with("medium");
    let first = frame(&mut state, &engine, &medium, false);
    let settled = frame(&mut state, &engine, &medium, false);
    assert!(
        settled.default_grids.is_empty(),
        "no reason, no default grid"
    );
    let (cols, rows) = first.terminal.expect("terminal");

    let wide = frame(&mut state, &engine, &bars_with("wide"), false);
    let (wide_cols, wide_rows) = wide.terminal.expect("terminal");
    assert_eq!(wide_rows, rows);
    // surface 폭이 44 px 줄어든 값이다.
    assert!(
        cols - wide_cols == 5 || cols - wide_cols == 6,
        "{cols} → {wide_cols}"
    );
    let expected = grid_of(PhysicalRect {
        width: PhysicalPx(W - 256.0),
        ..terminal_rect(&state)
    });
    assert_eq!(wide.default_grids, vec![expected]);
    assert_eq!(expected.0, ((W - 256.0) / CW) as usize);
    assert_eq!(wide.terminal_x, 256.0);

    let next = frame(&mut state, &engine, &bars_with("wide"), false);
    assert!(next.default_grids.is_empty());
    assert_eq!(next.terminal, wide.terminal);
}

/// 폭 단계를 바꾼 프레임의 기본 격자 효과를 Geometry 단계처럼 엔진에 적용하면 엔진의 새 터미널 기본 격자가 새
/// 배치의 작업 영역(1280 − 256 폭)을 셀로 나눈 값이다.
#[test]
fn a_width_step_change_sets_the_engine_default_grid() {
    let (mut state, mut session) = test_state();
    state.settle_frame_grid(
        &crate::adapters::ui::chrome::bay::with_bars(&bars_with("medium")),
        false,
        |layout| grid_of(work_area(layout)),
    );
    state.take_pending_intents();
    let resync = state.settle_frame_grid(
        &crate::adapters::ui::chrome::bay::with_bars(&bars_with("wide")),
        false,
        |layout| grid_of(work_area(layout)),
    );
    assert_eq!(resync, Some(false));
    for intent in state.take_pending_intents() {
        if let crate::intent::Intent::Frame(effect @ FrameEffect::Geometry(_)) = &intent.body {
            effect.apply(&mut session.borrow_mut(), None, &intent.origin);
        }
    }
    let engine = session.borrow_mut();
    let expected = grid_of(terminal_rect(&state));
    assert_eq!(expected.0, ((W - 256.0) / CW) as usize);
    assert_eq!(
        (engine.runtime.default_cols, engine.runtime.default_rows),
        expected
    );
}

/// 숨긴 사이드바를 보이면 같은 프레임에 PTY 격자와 기본 격자가 사이드바 폭만큼 준다.
#[test]
fn showing_the_sidebar_regrids_in_the_same_frame() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let engine = engine.read();
    let bars = BarsSettings::default();
    state.sidebar_visible[0] = false;
    let hidden = frame(&mut state, &engine, &bars, false);
    let hidden = frame(&mut state, &engine, &bars, false)
        .terminal
        .or(hidden.terminal);
    let (cols, rows) = hidden.expect("terminal");

    state.sidebar_visible[0] = true;
    let shown = frame(&mut state, &engine, &bars, false);
    let (shown_cols, shown_rows) = shown.terminal.expect("terminal");
    assert_eq!(shown_rows, rows);
    assert!(
        cols - shown_cols == 26 || cols - shown_cols == 27,
        "{cols} → {shown_cols}"
    );
    assert_eq!(
        shown.default_grids,
        vec![(
            ((W - 212.0) / CW) as usize,
            grid_of(terminal_rect(&state)).1
        )]
    );
    assert_eq!(shown.terminal_x, 212.0);
}

/// 무대 중 폭이 바뀌면 PTY 격자와 기본 격자는 그대로이고, 무대를 나온 첫 프레임에 한 번 갱신된다. 그다음 프레임에는
/// 갱신이 없다.
#[test]
fn a_width_change_under_the_stage_regrids_once_when_the_stage_closes() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let engine = engine.read();
    let medium = bars_with("medium");
    frame(&mut state, &engine, &medium, false);
    let before = frame(&mut state, &engine, &medium, false);

    assert!(state.open_fullscreen_stage("blank"));
    let staged = frame(&mut state, &engine, &bars_with("wide"), false);
    assert!(staged.default_grids.is_empty());
    assert_eq!(staged.terminal, None, "the stage keeps the PTY grid");
    let staged = frame(&mut state, &engine, &bars_with("wide"), false);
    assert!(staged.default_grids.is_empty());

    assert!(state.close_fullscreen_stage());
    let closed = frame(&mut state, &engine, &bars_with("wide"), false);
    assert_eq!(closed.default_grids.len(), 1, "{closed:?}");
    assert_eq!(closed.default_grids[0].0, ((W - 256.0) / CW) as usize);
    assert_ne!(closed.terminal, before.terminal);
    let after = frame(&mut state, &engine, &bars_with("wide"), false);
    assert!(after.default_grids.is_empty());
}

/// OS 배율 변경과 배치 변경이 같은 프레임이면 기본 격자는 새 배치로 한 번이다.
#[test]
fn a_rescale_and_a_relayout_in_one_frame_regrid_once() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let engine = engine.read();
    frame(&mut state, &engine, &bars_with("medium"), false);
    let both = frame(&mut state, &engine, &bars_with("narrow"), true);
    assert_eq!(
        both.default_grids,
        vec![grid_of(terminal_rect(&state))],
        "{both:?}"
    );
    assert_eq!(both.default_grids[0].0, ((W - 176.0) / CW) as usize);
}

/// 무대 종료와 새 사유가 겹친 프레임도 한 번이고, 보류 표시가 남지 않아 다음 프레임은 0번이다.
#[test]
fn a_stage_exit_with_a_fresh_reason_regrids_once() {
    let (mut state, _session) = test_state();
    assert!(state.open_fullscreen_stage("blank"));
    assert_eq!(state.take_default_grid_resync(true), None);
    assert!(state.stage_deferred_grid_resync);
    assert!(state.close_fullscreen_stage());
    assert_eq!(state.take_default_grid_resync(true), Some(true));
    assert_eq!(state.take_default_grid_resync(false), None);
}

/// 배치 확정은 설정이 바뀌지 않으면 같은 배치를 다시 넣고 거짓이다.
#[test]
fn settling_the_same_layout_reports_no_change() {
    let (mut state, _session) = test_state();
    let bars = BarsSettings::default();
    state.settle_bay_layout(&crate::adapters::ui::chrome::bay::with_bars(&bars));
    assert!(!state.settle_bay_layout(&crate::adapters::ui::chrome::bay::with_bars(&bars)));
    assert!(
        state.settle_bay_layout(&crate::adapters::ui::chrome::bay::with_bars(&bars_with(
            "narrow"
        )))
    );
}

fn bars_on(side: &str) -> BarsSettings {
    crate::adapters::ui::chrome::bars::sidebar_on(side)
}

/// 같은 폭으로 사이드바를 왼쪽에서 오른쪽으로 옮긴 프레임에, 작업 영역이 창 왼쪽 끝으로 옮기고 기본 격자를 한 번
/// 낸다. 격자 크기는 그대로다.
#[test]
fn moving_the_sidebar_to_the_other_edge_regrids_once_in_the_same_frame() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let engine = engine.read();
    let left = frame(&mut state, &engine, &bars_on("left"), false);
    frame(&mut state, &engine, &bars_on("left"), false);
    assert_eq!(left.terminal_x, 212.0);

    let right = frame(&mut state, &engine, &bars_on("right"), false);
    assert_eq!(right.terminal_x, 0.0);
    assert_eq!(right.terminal, left.terminal);
    assert_eq!(right.default_grids, vec![grid_of(terminal_rect(&state))]);
    let next = frame(&mut state, &engine, &bars_on("right"), false);
    assert!(next.default_grids.is_empty());
}

/// 두 사이드바가 선 창에서 오른쪽만 숨기면 같은 프레임에 PTY 격자와 기본 격자가 오른쪽 폭만큼 늘고, 왼쪽은 그대로다.
/// 다시 보이면 같은 프레임에 되돌아간다. 각 사이드바는 제 보임 값(`toggle_bar`)으로만 바뀐다.
#[test]
fn hiding_only_the_right_sidebar_regrids_in_the_same_frame() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let engine = engine.read();
    let mut both = bars_on("left");
    both.right.on = true;
    let settings = crate::settings::Settings {
        bars: both.clone(),
        ..Default::default()
    };
    frame(&mut state, &engine, &both, false);
    let shown = frame(&mut state, &engine, &both, false);
    assert!(shown.default_grids.is_empty());
    assert_eq!(shown.terminal_x, 212.0);
    assert_eq!(terminal_rect(&state).width.value(), W - 2.0 * 212.0);
    let (shown_cols, rows) = shown.terminal.expect("terminal");

    assert!(state.toggle_bar(&settings, tasty_bay_layout::BaySide::Right));
    assert_eq!(state.sidebar_visible, [true, false]);
    let hidden = frame(&mut state, &engine, &both, false);
    assert!(state.bay_layout.is_shown(tasty_bay_layout::BaySide::Left));
    assert!(!state.bay_layout.is_shown(tasty_bay_layout::BaySide::Right));
    assert_eq!(hidden.terminal_x, 212.0);
    assert_eq!(terminal_rect(&state).width.value(), W - 212.0);
    let (hidden_cols, hidden_rows) = hidden.terminal.expect("terminal");
    assert_eq!(hidden_rows, rows);
    assert!(
        hidden_cols - shown_cols == 26 || hidden_cols - shown_cols == 27,
        "{shown_cols} → {hidden_cols}"
    );
    assert_eq!(
        hidden.default_grids,
        vec![(
            ((W - 212.0) / CW) as usize,
            grid_of(terminal_rect(&state)).1
        )]
    );

    assert!(state.toggle_bar(&settings, tasty_bay_layout::BaySide::Right));
    let again = frame(&mut state, &engine, &both, false);
    assert_eq!(again.terminal, Some((shown_cols, rows)));
    assert_eq!(again.default_grids, vec![grid_of(terminal_rect(&state))]);
}

/// 상단바를 숨김에서 보임으로 바꾼 프레임에 사용 가능 높이가 밴드만큼 줄고, PTY 격자와 기본 격자가 그 높이를
/// 따른다. UI 배율을 바꿔 밴드 높이가 바뀐 프레임에도 한 번 갱신되고, 그다음 프레임에는 갱신이 없다.
#[test]
fn showing_the_top_bar_or_rescaling_its_band_regrids_once() {
    let (mut state, mut session) = test_state();
    let engine = session.borrow_mut();
    let engine = engine.read();
    let mut settings = crate::settings::Settings::default();
    settings.bars.top.on = true;
    state.top_bar_visible = false;
    frame_with(&mut state, &engine, &settings, false);
    let hidden = frame_with(&mut state, &engine, &settings, false);
    let before = terminal_rect(&state);
    assert!(hidden.default_grids.is_empty());

    state.top_bar_visible = true;
    let shown = frame_with(&mut state, &engine, &settings, false);
    let band = crate::adapters::ui::chrome::bay::band_thickness(&settings).value();
    let after = terminal_rect(&state);
    assert_eq!(after.height.value(), before.height.value() - band);
    assert_eq!(after.y.value(), before.y.value() + band);
    assert_eq!(shown.default_grids, vec![grid_of(after)]);
    assert_eq!(shown.terminal, Some(grid_of(after)));
    assert!(
        frame_with(&mut state, &engine, &settings, false)
            .default_grids
            .is_empty()
    );

    settings.appearance.ui_scale = "large".to_string();
    let rescaled = frame_with(&mut state, &engine, &settings, false);
    let large = crate::adapters::ui::chrome::bay::band_thickness(&settings).value();
    assert_ne!(large, band);
    assert_eq!(
        terminal_rect(&state).height.value(),
        before.height.value() - large
    );
    assert_eq!(rescaled.default_grids.len(), 1);
    assert!(
        frame_with(&mut state, &engine, &settings, false)
            .default_grids
            .is_empty()
    );
}
