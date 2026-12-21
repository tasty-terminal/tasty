use super::*;
use tasty_core::{DomainEvent as E, Placement, Ratio, SplitSpec, SurfaceSpec};

/// 탭 바 높이. 시험의 pane 내용 영역은 pane 높이에서 이 값을 뺀 것이다.
const TAB_BAR: f32 = 30.0;

/// 탐색기 칸 하한. 시험 geometry 의 scale 이 1.0 이라 논리 px 그대로 물리 px 이다.
fn floor() -> f32 {
    crate::theme::theme().explorer_min_height().value()
}

fn geometry(content_height: f32) -> SplitGeometry {
    SplitGeometry {
        terminal_rect: PhysicalRect {
            x: PhysicalPx(0.0),
            y: PhysicalPx(0.0),
            width: PhysicalPx(800.0),
            height: PhysicalPx(content_height + TAB_BAR),
        },
        tab_bar_height: PhysicalPx(TAB_BAR),
        scale: 1.0,
    }
}

/// 시험 workspace(1)를 보여 주는 창 하나.
fn shown(content_height: f32) -> [ShownWorkspace; 1] {
    [ShownWorkspace {
        workspace: 1,
        geometry: geometry(content_height),
    }]
}

fn spec(id: u32, kind: &str) -> SurfaceSpec {
    SurfaceSpec {
        id,
        kind: kind.into(),
        data: None,
    }
}

fn split(direction: SplitDirection) -> SplitSpec {
    SplitSpec {
        direction,
        ratio: Ratio::from_f32(0.5),
        placement: Placement::After,
    }
}

/// pane 10 하나, 탭 100 에 surface 1000(`first`). `stacked` 이면 그 아래에 surface 1001(`second`)을
/// 0.5 로 쌓는다.
fn session(
    first: &str,
    stacked: Option<&str>,
) -> crate::runtime::engine::engine_session::EngineSession {
    let mut events = vec![
        E::CategoryCreated {
            id: 0,
            name: "normal".into(),
            index: 0,
        },
        E::WorkspaceCreated {
            id: 1,
            name: "w".into(),
            category: 0,
            index: 0,
            pane: 10,
        },
        E::TabCreated {
            id: 100,
            pane: 10,
            index: 0,
            name: "t".into(),
            surface: spec(1000, first),
        },
    ];
    if let Some(second) = stacked {
        events.push(E::SurfaceSplit {
            target: 1000,
            surface: spec(1001, second),
            split: split(SplitDirection::Horizontal),
        });
    }
    let mut model = crate::state::tests::test_model(events);
    model.applied.revision = Some(1);
    crate::state::tests::test_state_from_model(model).1
}

fn surface_split(target: u32, direction: SplitDirection) -> CreationDestination {
    CreationDestination::Split {
        target,
        split: split(direction),
    }
}

fn ratio(destination: &CreationDestination) -> f32 {
    match destination {
        CreationDestination::Split { split, .. } | CreationDestination::Pane { split, .. } => {
            split.ratio.to_f32()
        }
        _ => unreachable!("split destination"),
    }
}

/// 비율 `r` 로 높이 `h` 를 surface 분할했을 때 (첫째, 둘째) 높이.
fn halves(h: f32, r: f32) -> (f32, f32) {
    let (a, b) = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(800.0),
        height: PhysicalPx(h),
    }
    .split_with_gap(SplitDirection::Horizontal, r, SURFACE_BORDER_WIDTH);
    (a.height.value(), b.height.value())
}

fn reason(response: &JsonRpcResponse) -> (i32, String, serde_json::Value) {
    let error = response.error.as_ref().expect("refusal");
    (
        error.code,
        error.message.clone(),
        error.data.clone().unwrap_or_default()["reason"].clone(),
    )
}

/// 636px 열의 탐색기 칸을 두 번 나눈다. 첫 split 은 0.5 그대로 두 칸 모두 하한 이상이고,
/// 둘째 split 은 탐색기 칸이 하한을 지키도록 비율을 고친다.
#[test]
fn splitting_a_636px_explorer_column_twice_keeps_the_explorer_at_the_floor() {
    let first = session("explorer", None);
    let mut destination = surface_split(1000, SplitDirection::Horizontal);
    hold(
        &mut destination,
        "terminal",
        &first.core_state,
        &shown(636.0),
    )
    .unwrap();
    assert_eq!(ratio(&destination), 0.5);
    let (explorer, _) = halves(636.0, 0.5);
    assert!(explorer >= floor(), "{explorer}");

    // 첫 split 의 결과(위 탐색기 317, 아래 터미널 318)에서 탐색기를 다시 나눈다.
    let second = session("explorer", Some("terminal"));
    let mut destination = surface_split(1000, SplitDirection::Horizontal);
    hold(
        &mut destination,
        "terminal",
        &second.core_state,
        &shown(636.0),
    )
    .unwrap();
    let r = ratio(&destination);
    assert!(
        r > 0.5,
        "ratio stays at {r}, explorer would be {}",
        halves(explorer, 0.5).0
    );
    let (kept, sibling) = halves(explorer, r);
    assert!(kept >= floor(), "explorer {kept}");
    assert!(
        kept < floor() + 1.0,
        "the divider moves only as far as the floor needs: {kept}"
    );
    assert!(sibling > 0.0 && r < 1.0, "sibling {sibling}, ratio {r}");
}

/// 형제 칸도 탐색기라 둘 다 하한을 지킬 수 없으면 거절하고, 비율을 바꾸지 않는다.
#[test]
fn a_split_that_cannot_keep_both_explorers_is_refused() {
    let second = session("explorer", Some("terminal"));
    let mut destination = surface_split(1000, SplitDirection::Horizontal);
    let refused = hold(
        &mut destination,
        "explorer",
        &second.core_state,
        &shown(636.0),
    )
    .unwrap_err();
    let (code, message, why) = reason(&refused);
    assert_eq!(code, -32602);
    assert_eq!(why, REFUSAL_REASON);
    assert_eq!(message, "split refused: not enough room");
    assert_eq!(ratio(&destination), 0.5);
}

/// 새로 만드는 탐색기 칸(둘째 칸)도 하한을 지키도록 분할선을 위로 옮긴다.
#[test]
fn a_new_explorer_cell_gets_the_floor() {
    let second = session("explorer", Some("terminal"));
    let mut destination = surface_split(1001, SplitDirection::Horizontal);
    hold(
        &mut destination,
        "explorer",
        &second.core_state,
        &shown(636.0),
    )
    .unwrap();
    let r = ratio(&destination);
    let (_, terminal_height) = halves(636.0, 0.5);
    let (_, explorer) = halves(terminal_height, r);
    assert!(
        r < 0.5 && explorer >= floor(),
        "ratio {r}, explorer {explorer}"
    );
}

/// 옆으로 나누는 split 은 높이를 바꾸지 않는다. 창이 작아 이미 하한보다 낮은 탐색기라도 거절하지 않는다.
#[test]
fn a_side_by_side_split_of_a_short_explorer_is_left_alone() {
    let short = session("explorer", None);
    let mut destination = surface_split(1000, SplitDirection::Vertical);
    hold(
        &mut destination,
        "terminal",
        &short.core_state,
        &shown(120.0),
    )
    .unwrap();
    assert_eq!(ratio(&destination), 0.5);
}

/// pane 분할은 대상 pane 안의 탐색기 칸 높이를 함께 줄이므로 같은 하한을 지킨다.
#[test]
fn a_pane_split_keeps_the_explorer_inside_the_target_pane() {
    let first = session("explorer", None);
    let mut destination = CreationDestination::Pane {
        target: 10,
        pane: 0,
        tab: 0,
        split: split(SplitDirection::Horizontal),
    };
    // pane 높이 330 → 0.5 면 위 pane 내용이 164 - 30 = 134 로 하한 아래다.
    hold(
        &mut destination,
        "terminal",
        &first.core_state,
        &shown(300.0),
    )
    .unwrap();
    let r = ratio(&destination);
    let (top, _) = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(800.0),
        height: PhysicalPx(300.0 + TAB_BAR),
    }
    .split_with_gap(
        SplitDirection::Horizontal,
        r,
        PANE_BORDER_WIDTH.to_physical(1.0),
    );
    assert!(
        top.height.value() - TAB_BAR >= floor(),
        "ratio {r}, top {:?}",
        top.height
    );
}

/// 창이 없는 엔진(헤드리스)은 칸을 그리지 않으므로 하한이 없다.
#[test]
fn without_a_window_the_ratio_is_left_alone() {
    let second = session("explorer", Some("terminal"));
    let mut destination = surface_split(1000, SplitDirection::Horizontal);
    hold(&mut destination, "explorer", &second.core_state, &[]).unwrap();
    assert_eq!(ratio(&destination), 0.5);
}

/// 탐색기가 아닌 칸끼리의 split 은 그대로 둔다.
#[test]
fn a_split_without_explorers_is_left_alone() {
    let terminals = session("terminal", Some("terminal"));
    let mut destination = surface_split(1000, SplitDirection::Horizontal);
    hold(
        &mut destination,
        "terminal",
        &terminals.core_state,
        &shown(100.0),
    )
    .unwrap();
    assert_eq!(ratio(&destination), 0.5);
}

fn sibling_min() -> f32 {
    crate::theme::theme().split_sibling_min_height().value()
}

/// 탐색기가 걸린 새 분할은 탐색기가 아닌 형제 칸을 `split-sibling-min-height` 아래로 만들지 않는다.
/// 탐색기 하한과 형제 칸 최소를 함께 지키는 비율에서 멈춘다.
#[test]
fn a_new_split_keeps_a_non_explorer_sibling_at_its_minimum() {
    let explorer = session("explorer", None);
    let height = floor() + sibling_min() + 20.0;
    let mut destination = surface_split(1000, SplitDirection::Horizontal);
    hold(
        &mut destination,
        "terminal",
        &explorer.core_state,
        &shown(height),
    )
    .unwrap();
    let r = ratio(&destination);
    let (kept, sibling) = halves(height, r);
    assert!(kept >= floor(), "explorer {kept}");
    assert!(sibling >= sibling_min(), "ratio {r}, sibling {sibling}");
}

/// 탐색기 하한을 지키면 형제 칸이 최소보다 낮아지는 높이에서는 split 을 거절한다.
#[test]
fn a_split_that_would_leave_a_sliver_sibling_is_refused() {
    let explorer = session("explorer", None);
    let height = floor() + sibling_min() - 10.0;
    let mut destination = surface_split(1000, SplitDirection::Horizontal);
    let refused = hold(
        &mut destination,
        "terminal",
        &explorer.core_state,
        &shown(height),
    )
    .unwrap_err();
    assert_eq!(reason(&refused).2, REFUSAL_REASON);
    assert_eq!(ratio(&destination), 0.5);
}

/// pane 분할의 새 pane 도 형제 칸 최소를 pane 탭 줄을 포함한 높이로 지킨다.
#[test]
fn a_pane_split_keeps_the_new_pane_at_the_sibling_minimum() {
    let first = session("explorer", None);
    let content = floor() + sibling_min() + 40.0;
    let mut destination = CreationDestination::Pane {
        target: 10,
        pane: 0,
        tab: 0,
        split: split(SplitDirection::Horizontal),
    };
    hold(
        &mut destination,
        "terminal",
        &first.core_state,
        &shown(content),
    )
    .unwrap();
    let r = ratio(&destination);
    let (top, bottom) = PhysicalRect {
        x: PhysicalPx(0.0),
        y: PhysicalPx(0.0),
        width: PhysicalPx(800.0),
        height: PhysicalPx(content + TAB_BAR),
    }
    .split_with_gap(
        SplitDirection::Horizontal,
        r,
        PANE_BORDER_WIDTH.to_physical(1.0),
    );
    assert!(
        top.height.value() - TAB_BAR >= floor(),
        "ratio {r}, top {top:?}"
    );
    assert!(
        bottom.height.value() >= sibling_min(),
        "ratio {r}, bottom {bottom:?}"
    );
}

/// 같은 workspace 를 여러 창이 보여 주면 가장 큰 창으로 판정한다.
#[test]
fn the_largest_view_of_the_workspace_decides() {
    let second = session("explorer", Some("terminal"));
    let views = [
        ShownWorkspace {
            workspace: 1,
            geometry: geometry(300.0),
        },
        ShownWorkspace {
            workspace: 1,
            geometry: geometry(900.0),
        },
    ];
    let mut destination = surface_split(1000, SplitDirection::Horizontal);
    hold(&mut destination, "explorer", &second.core_state, &views).unwrap();
    let r = ratio(&destination);
    let (explorer, _) = halves(900.0, 0.5);
    let (top, bottom) = halves(explorer, r);
    assert!(
        top >= floor() && bottom >= floor(),
        "ratio {r}: {top} / {bottom}"
    );
}

/// 그 workspace 를 보여 주는 창이 없으면 다른 workspace 를 보여 주는 창이 있어도 하한을 건너뛴다.
#[test]
fn a_workspace_no_window_shows_is_split_without_the_floor() {
    let second = session("explorer", Some("terminal"));
    let views = [ShownWorkspace {
        workspace: 2,
        geometry: geometry(636.0),
    }];
    let mut destination = surface_split(1000, SplitDirection::Horizontal);
    hold(&mut destination, "explorer", &second.core_state, &views).unwrap();
    assert_eq!(ratio(&destination), 0.5);
}

#[test]
fn before_keeps_the_original_explorer_in_the_second_slot() {
    let state = session("explorer", None);
    for pane in [false, true] {
        let mut spec = split(SplitDirection::Horizontal);
        spec.placement = Placement::Before;
        let mut dest = if pane {
            CreationDestination::Pane {
                target: 10,
                pane: 0,
                tab: 0,
                split: spec,
            }
        } else {
            CreationDestination::Split {
                target: 1000,
                split: spec,
            }
        };
        hold(&mut dest, "terminal", &state.core_state, &shown(300.0)).unwrap();
        assert!(
            ratio(&dest) < 0.5,
            "existing explorer needs the larger second slot"
        );
        assert!(hold(&mut dest, "explorer", &state.core_state, &shown(300.0)).is_err());
    }
}
