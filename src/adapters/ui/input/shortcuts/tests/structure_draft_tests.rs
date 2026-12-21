//! 생성 대기 초안이 대상인 구조 명령. 초안이 기댄 기존 pane 이 대상이면 바로 보내고, 초안이 만들 단위가
//! 대상이면 걸어 두었다가 생성된 surface(또는 그 pane)에서 실행하며, 생성이 실패하면 버린다.

use super::structure;
use super::structure_tests::resolved;
use crate::adapters::ui::menus::tools_menu::run_deferred_tools;
use crate::app::command::DomainIntent;
use crate::intent::{Intent, StructureTarget};
use crate::model::SplitDirection;
use crate::runtime::engine::engine_session::EngineSession;
use crate::state::MainViewState;
use crate::state::attach_pending::deferred::settle_first_created;

/// 생성 대기 초안을 대상으로 한 구조 명령의 장면. 초안의 기준 surface 와 초안 id 를 돌려준다.
fn draft_scene(
    op: impl FnOnce(u32) -> tasty_ipc::stream::StructuralOp,
) -> (
    MainViewState,
    EngineSession,
    u32,
    crate::state::attach_pending::PendingId,
    impl Sized,
) {
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let read = engine.read();
    let anchor = state.focused_surface_id(&read).expect("focused surface");
    let draft = crate::state::tests::select_pending_draft_for(&mut state, &read, op);
    let id = state
        .command_target(&read)
        .draft
        .expect("the draft is the target");
    drop(read);
    (state, engine, anchor, id, draft)
}

fn split_pane_op(anchor: u32) -> tasty_ipc::stream::StructuralOp {
    tasty_ipc::stream::StructuralOp::SplitPane {
        placement: Default::default(),
        anchor_surface_id: anchor,
        direction: tasty_ipc::stream::SplitAxis::Vertical,
        surface_kind: "terminal".into(),
        params: serde_json::json!({}),
        inherit_cwd: None,
    }
}

fn split_surface_op(anchor: u32) -> tasty_ipc::stream::StructuralOp {
    tasty_ipc::stream::StructuralOp::SplitSurface {
        placement: Default::default(),
        surface_id: anchor,
        direction: tasty_ipc::stream::SplitAxis::Vertical,
        surface_kind: "terminal".into(),
        params: serde_json::json!({}),
        inherit_cwd: None,
    }
}

fn new_tab_op(anchor: u32) -> tasty_ipc::stream::StructuralOp {
    tasty_ipc::stream::StructuralOp::NewTab {
        anchor_surface_id: anchor,
        surface_kind: "terminal".into(),
        params: serde_json::json!({}),
        inherit_cwd: None,
    }
}

/// 새 탭 초안이 대상이면 pane 명령은 초안이 기댄 기존 pane 이 대상이라 바로 보낸다.
#[test]
fn a_pane_command_for_a_new_tab_draft_goes_to_its_pane_now() {
    let (mut state, engine, anchor, id, _draft) = draft_scene(new_tab_op);
    let read = engine.read();
    let pane = read.find_pane_for_surface(anchor).expect("anchor pane");
    let target = state.command_target(&read);
    structure::split_pane(
        &mut state,
        &read,
        &target,
        SplitDirection::Vertical,
        "split_pane_vertical",
    );
    structure::restore_closed(&mut state, &read, &target, "restore_closed");
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
    let intents = state.take_pending_intents();
    assert!(intents.iter().any(|i| matches!(
        i.body,
        Intent::SplitPane { target: StructureTarget { pane: Some(p), .. }, .. } if p == pane
    )));
    assert!(intents.iter().any(|i| matches!(
        i.body,
        Intent::RestoreClosedItem { pane: Some(p) } if p == pane
    )));
}

/// 새 탭·surface 분할 초안이 대상이면 터미널 새 탭(키·팔레트·더블탭)은 기댄 pane 에 바로 보내고, cwd 원본은
/// 입력 때 초안 뒤 탭에서 골라져 있던 surface 다. mirror 로 넘길 때도 그 surface 를 원본으로 싣는다.
#[test]
fn a_terminal_new_tab_for_a_draft_on_its_pane_keeps_the_base_surface_as_cwd_source() {
    use crate::app::services::impl_mirror::{ClientCwd, build_mirror_forward_op};
    use tasty_ipc::stream::InheritCwd;
    for op in [new_tab_op, split_surface_op] {
        let (mut state, engine, anchor, id, _draft) = draft_scene(op);
        let read = engine.read();
        let pane = read.find_pane_for_surface(anchor).expect("anchor pane");
        let target = state.command_target(&read);
        assert_eq!(target.draft_base_surface, Some(anchor));
        structure::new_terminal_tab(&mut state, &read, &target, "new_tab");
        assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
        let intents = state.take_pending_intents();
        assert_eq!(intents.len(), 1);
        assert!(
            matches!(
                intents[0].body,
                Intent::NewTab {
                    target: StructureTarget {
                        pane: Some(p),
                        cwd_source: Some(s),
                    },
                    ..
                } if p == pane && s == anchor
            ),
            "{:?}",
            intents[0].body
        );
        let domain = resolved(&state, &engine, &intents[0])
            .domain()
            .expect("resolved");
        let client = ClientCwd {
            presentation: Some(&state.navigation),
            inherit: true,
        };
        assert_eq!(
            build_mirror_forward_op(&engine.core_state, &domain, &client)
                .expect("creation op")
                .inherit_cwd(),
            Some(&InheritCwd::Surface(anchor))
        );
    }
}

/// surface 분할 초안이 대상이면 surface 분할은 만들 surface 가 대상이라 걸어 두고, 생성된 surface 를
/// 나눈다. pane 명령은 그 초안이 기댄 기존 pane 이 대상이라 바로 보낸다.
#[test]
fn a_surface_split_for_a_surface_draft_waits_for_the_created_surface() {
    let (mut state, engine, anchor, id, _draft) = draft_scene(split_surface_op);
    let read = engine.read();
    let target = state.command_target(&read);
    structure::split_surface(
        &mut state,
        &read,
        &target,
        SplitDirection::Horizontal,
        "split_surface_horizontal",
    );
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 1);
    assert!(state.take_pending_intents().is_empty());
    structure::new_tab(
        &mut state,
        &read,
        &target,
        None,
        serde_json::Value::Null,
        "new_tab",
    );
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 1);
    assert_eq!(state.take_pending_intents().len(), 1);
    settle_first_created(&mut state, &engine.core_state, anchor);
    run_deferred_tools(&mut state, &read);
    let intents = state.take_pending_intents();
    assert_eq!(intents.len(), 1);
    assert!(matches!(
        intents[0].body,
        Intent::SplitSurface {
            direction: SplitDirection::Horizontal,
            surface: Some(s),
        } if s == anchor
    ));
}

/// 새 pane 초안이 대상이면 pane 명령(분할·새 탭·복원)을 걸어 두고, 생성된 surface 의 pane 에 보낸다.
#[test]
fn pane_commands_for_a_pane_draft_wait_for_the_created_pane() {
    let (mut state, engine, anchor, id, _draft) = draft_scene(split_pane_op);
    let read = engine.read();
    let pane = read.find_pane_for_surface(anchor).expect("anchor pane");
    let target = state.command_target(&read);
    structure::split_pane(
        &mut state,
        &read,
        &target,
        SplitDirection::Vertical,
        "split_pane_vertical",
    );
    structure::new_terminal_tab(&mut state, &read, &target, "new_tab");
    structure::restore_closed(&mut state, &read, &target, "restore_closed");
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 3);
    assert!(state.take_pending_intents().is_empty());
    settle_first_created(&mut state, &engine.core_state, anchor);
    run_deferred_tools(&mut state, &read);
    let intents = state.take_pending_intents();
    assert_eq!(intents.len(), 3);
    let at = StructureTarget {
        pane: Some(pane),
        cwd_source: Some(anchor),
    };
    assert!(matches!(&intents[0].body, Intent::SplitPane { target, .. } if *target == at));
    assert!(matches!(&intents[1].body, Intent::NewTab { target, .. } if *target == at));
    assert!(matches!(
        &intents[2].body,
        Intent::RestoreClosedItem { pane: Some(p) } if *p == pane
    ));
}

/// 걸어 둔 명령은 생성된 `local` 을 대상으로 실행한다. 실행 때의 포커스(pane 20)로 바꿔 읽지 않는다.
#[test]
fn a_held_command_runs_on_the_created_surface_not_the_focus() {
    use crate::state::attach_pending::deferred::HeldStructure;
    let (mut state, engine) = crate::state::tests::two_pane_fixture();
    state.select_pane(&engine.core_state, 20);
    let read = engine.read();
    for command in [
        HeldStructure::SplitPane(SplitDirection::Vertical),
        HeldStructure::SplitSurface(SplitDirection::Vertical),
        HeldStructure::NewTab {
            kind: None,
            params: serde_json::Value::Null,
        },
        HeldStructure::Restore,
    ] {
        structure::run_held(&mut state, &read, command.clone(), "held", 101);
        let intents = state.take_pending_intents();
        let domain = resolved(&state, &engine, &intents[0]).domain();
        let ok = match &domain {
            Some(DomainIntent::SplitPane { target_pane_id, .. }) => *target_pane_id == 10,
            Some(DomainIntent::SplitSurface {
                target_surface_id, ..
            }) => *target_surface_id == 101,
            Some(DomainIntent::CreateTab {
                pane_id,
                cwd_source,
                ..
            }) => *pane_id == 10 && *cwd_source == Some(101),
            Some(DomainIntent::RestoreClosedItem { target_pane_id, .. }) => {
                *target_pane_id == Some(10)
            }
            _ => false,
        };
        assert!(ok, "{command:?} -> {domain:?}");
    }
}

/// 입력 뒤 초안이 실패로 끝났으면 걸어 둔 명령을 실행하지 않고 버린다. 이미 끝난 초안이 대상이면
/// 걸지도 보내지도 않는다.
#[test]
fn a_held_structure_command_of_a_failed_draft_is_dropped() {
    let (mut state, engine, _anchor, id, _draft) = draft_scene(split_pane_op);
    let read = engine.read();
    let target = state.command_target(&read);
    structure::split_pane(
        &mut state,
        &read,
        &target,
        SplitDirection::Vertical,
        "split_pane_vertical",
    );
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 1);
    let entry = &state.attach_pending.entries[0];
    entry.receipt.bind(0);
    let epoch = entry.epoch.clone().unwrap();
    state.attach_pending.result(&epoch, 0, None, false);
    state.attach_pending.retain(&engine.core_state);
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
    run_deferred_tools(&mut state, &read);
    assert!(state.take_pending_intents().is_empty());
    structure::split_pane(
        &mut state,
        &read,
        &target,
        SplitDirection::Vertical,
        "split_pane_vertical",
    );
    structure::split_surface(
        &mut state,
        &read,
        &target,
        SplitDirection::Vertical,
        "split_surface_vertical",
    );
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
    assert!(state.take_pending_intents().is_empty());
}

/// 다른 초안이 선택돼 있어도 대상을 직접 가리키는 입력(탭 바 새 탭 버튼)은 거절하지 않는다.
#[test]
fn a_command_on_an_explicit_target_is_not_held_by_a_selected_draft() {
    use crate::adapters::ui::chrome::tab_bar::{TabBarAction, apply_tab_bar_actions};
    let (mut state, engine, anchor, id, _draft) = draft_scene(split_pane_op);
    let read = engine.read();
    let pane = read.find_pane_for_surface(anchor).expect("anchor pane");
    apply_tab_bar_actions(
        &mut state,
        &read,
        vec![TabBarAction::AddTab { pane_id: pane }],
        &[],
        160.0,
        1.0,
    );
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
    assert!(state.take_pending_intents().iter().any(|i| matches!(
        i.body,
        Intent::NewTab { target: StructureTarget { pane: Some(p), .. }, .. } if p == pane
    )));
}

fn open_surface_item() -> crate::plugin::tool_registry::ToolItem {
    crate::adapters::ui::menus::tools_menu::command_item(
        "com.example.viewer",
        "open",
        crate::plugin::manifest::ToolAction::OpenSurface {
            surface_kind: "explorer".into(),
        },
    )
}

fn invoked() -> crate::state::attach_pending::deferred::InvokedNotice {
    crate::state::attach_pending::deferred::InvokedNotice {
        plugin_id: "com.example.viewer".into(),
        command_id: "open".into(),
        surface_id: None,
    }
}

fn opens_explorer_at(intent: &crate::intent::DispatchedIntent, pane: u32, source: u32) -> bool {
    matches!(
        &intent.body,
        Intent::NewTab {
            kind: Some(kind),
            target: StructureTarget {
                pane: Some(p),
                cwd_source: Some(s),
            },
            ..
        } if kind == "explorer" && *p == pane && *s == source
    )
}

/// 도구 메뉴·팔레트·명령 단축키의 plugin surface 열기(OpenSurface)는 pane 명령이다. 새 탭·surface 분할
/// 초안이 대상이면 초안이 기댄 pane 에 지금 열고 cwd 원본은 초안 뒤 surface 다. 실행하므로 알린다.
#[test]
fn an_open_surface_command_for_a_draft_on_its_pane_opens_there_now() {
    use crate::adapters::ui::menus::tools_menu::{ToolRun, run_tool};
    for op in [new_tab_op, split_surface_op] {
        let (mut state, engine, anchor, id, _draft) = draft_scene(op);
        let read = engine.read();
        let pane = read.find_pane_for_surface(anchor).expect("anchor pane");
        let target = state.command_target(&read);
        let mut notified = 0;
        let run = run_tool(
            &mut state,
            &read,
            &open_surface_item(),
            &target,
            Some(invoked()),
            |_| notified += 1,
        );
        assert_eq!(run, Ok(ToolRun::Ran));
        assert_eq!(notified, 1);
        assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
        let intents = state.take_pending_intents();
        assert_eq!(intents.len(), 1);
        assert!(
            opens_explorer_at(&intents[0], pane, anchor),
            "{:?}",
            intents[0].body
        );
    }
}

/// 새 pane 초안이 대상이면 만들 pane 이 대상이라 걸어 두고 알리지 않는다. 생성이 끝나 실행할 때 알리고
/// 생성된 surface 의 pane 에 연다.
#[test]
fn an_open_surface_command_for_a_pane_draft_waits_and_notifies_when_run() {
    use crate::adapters::ui::menus::tools_menu::{ToolRun, run_tool};
    let (mut state, engine, anchor, id, _draft) = draft_scene(split_pane_op);
    let read = engine.read();
    let pane = read.find_pane_for_surface(anchor).expect("anchor pane");
    let target = state.command_target(&read);
    let mut notified = 0;
    let run = run_tool(
        &mut state,
        &read,
        &open_surface_item(),
        &target,
        Some(invoked()),
        |_| notified += 1,
    );
    assert_eq!(run, Ok(ToolRun::Deferred(id)));
    assert_eq!(notified, 0);
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 1);
    assert!(state.take_pending_intents().is_empty());
    settle_first_created(&mut state, &engine.core_state, anchor);
    let notices = run_deferred_tools(&mut state, &read);
    assert_eq!(notices, vec![invoked()]);
    let intents = state.take_pending_intents();
    assert_eq!(intents.len(), 1);
    assert!(
        opens_explorer_at(&intents[0], pane, anchor),
        "{:?}",
        intents[0].body
    );
}

/// 대상 초안이 이미 끝났으면 surface 열기는 실행하지도 알리지도 않는다. 팔레트가 Enter 뒤 늦게 실행해도 같다.
#[test]
fn an_open_surface_command_for_a_finished_draft_is_neither_run_nor_announced() {
    use crate::adapters::ui::menus::tools_menu::{ToolBlocked, run_tool};
    let (mut state, engine, _anchor, id, _draft) = draft_scene(new_tab_op);
    let read = engine.read();
    let target = state.command_target(&read);
    let entry = &state.attach_pending.entries[0];
    entry.receipt.bind(0);
    let epoch = entry.epoch.clone().unwrap();
    state.attach_pending.result(&epoch, 0, None, false);
    state.attach_pending.retain(&engine.core_state);
    let mut notified = 0;
    let run = run_tool(
        &mut state,
        &read,
        &open_surface_item(),
        &target,
        Some(invoked()),
        |_| notified += 1,
    );
    assert_eq!(run, Err(ToolBlocked::DraftGone));
    crate::app::dispatch::palette_plugin_commands::run_palette_command(
        &mut state,
        &read,
        &open_surface_item(),
        &target,
        |_| notified += 1,
    );
    assert_eq!(notified, 0);
    assert_eq!(state.attach_pending.deferred.waiting_for(id), 0);
    assert!(state.take_pending_intents().is_empty());
}

/// 팔레트가 Enter 뒤 실행하는 surface 열기도 새 탭 초안이면 기댄 pane 에 열고 알린다.
#[test]
fn a_palette_open_surface_for_a_new_tab_draft_opens_on_its_pane() {
    let (mut state, engine, anchor, _id, _draft) = draft_scene(new_tab_op);
    let read = engine.read();
    let pane = read.find_pane_for_surface(anchor).expect("anchor pane");
    let target = state.command_target(&read);
    let mut notified = 0;
    crate::app::dispatch::palette_plugin_commands::run_palette_command(
        &mut state,
        &read,
        &open_surface_item(),
        &target,
        |_| notified += 1,
    );
    assert_eq!(notified, 1);
    let intents = state.take_pending_intents();
    assert_eq!(intents.len(), 1);
    assert!(
        opens_explorer_at(&intents[0], pane, anchor),
        "{:?}",
        intents[0].body
    );
}

/// 팔레트 Enter 뒤 App 이 큐를 처리하기 전에 초안 뒤 탭의 선택 surface 가 바뀌어도, 새 탭 초안에 여는 surface
/// 의 cwd 원본은 Enter 때 골라져 있던 surface 다. 처리 때 판정하는 것은 초안이 아직 기다리는지뿐이다.
#[test]
fn a_palette_open_surface_for_a_draft_keeps_the_cwd_source_chosen_at_enter() {
    let (mut state, session, target, _draft) =
        crate::state::attach_pending::draft_action_tests::split_tab_with_a_draft();
    let read = session.read();
    let pane = read.find_pane_by_id(1).expect("pane");
    assert_eq!(state.navigation.surface_id(&pane.tabs[0]), Some(13));
    let mut notified = 0;
    crate::app::dispatch::palette_plugin_commands::run_palette_command(
        &mut state,
        &read,
        &open_surface_item(),
        &target,
        |_| notified += 1,
    );
    assert_eq!(notified, 1);
    let intents = state.take_pending_intents();
    assert_eq!(intents.len(), 1);
    assert!(
        opens_explorer_at(&intents[0], 1, 11),
        "{:?}",
        intents[0].body
    );
}

/// 생성 대기 초안이 선택돼 있으면 키 입력 surface 는 없지만 명령 대상은 초안의 pane·탭·surface 다. 그래서 경로는
/// 그 level 을 갖고, 초안 pane 에 보내는 새 탭 단축키와 초안에 걸어 두는 Surface 단축키가 매칭된다. 단축키 단계
/// (`handle_shortcut_after_edit_judgment` → `run_target_shortcuts`)가 쓰는 값(`focus_path_levels` →
/// `path_keybindings` → 명령 대상)을 같은 순서로 부른다.
#[test]
fn a_selected_draft_keeps_its_pane_tab_and_surface_shortcuts() {
    use crate::adapters::ui::input::key_level::KeyLevel;
    use crate::adapters::ui::input::key_path::{allows, focus_path_levels, path_keybindings};
    use crate::state::focusing::focus_node::FocusNode;
    use winit::keyboard::{Key, ModifiersState, SmolStr};
    let (mut state, engine) = crate::state::tests::test_mirror_state();
    let read = engine.read();
    let anchor = state.focused_surface_id(&read).expect("focused surface");
    let pane = read.find_pane_for_surface(anchor).expect("anchor pane");
    let _draft = crate::state::tests::select_pending_draft(&mut state, &read);
    assert_eq!(state.focus_node(&read), FocusNode::Surface(None));
    let path = focus_path_levels(&state, &read);
    for level in [KeyLevel::Surface, KeyLevel::Tab, KeyLevel::Pane] {
        assert!(allows(path, level), "{level:?} is on the draft path");
    }
    let kb = crate::settings::KeybindingSettings {
        new_tab: vec!["ctrl+t".into()],
        refresh: vec!["f5".into()],
        ..Default::default()
    };
    let filtered = path_keybindings(&kb, path);
    assert_eq!(filtered.refresh, kb.refresh);
    let target = state.command_target(&read);
    assert!(crate::view::main::MainView::match_create_bindings(
        &mut state,
        &read,
        &target,
        super::captured::HostCommands::capture(
            &filtered,
            Default::default(),
            true,
            &Key::Character(SmolStr::new("t")),
            ModifiersState::CONTROL
        )
        .at(crate::adapters::ui::input::key_level::KeyLevel::Pane),
    ));
    assert!(state.take_pending_intents().iter().any(|i| matches!(
        i.body,
        crate::intent::Intent::NewTab {
            target: crate::intent::StructureTarget { pane: Some(p), .. },
            ..
        } if p == pane
    )));
}
