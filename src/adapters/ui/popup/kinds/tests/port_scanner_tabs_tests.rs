//! 실제 팝업 층에서 탭 전환과 키 입력, 조회 슬롯의 수명을 확인한다.
use super::*;
use crate::adapters::ui::popup::{
    PopupCloseReason, PopupScope,
    key_input::window_input_test_support::{
        click_widget_at, layer_click, layer_escape, layer_frame, painted_at,
    },
};
use tasty_ui_widgets::{FavoriteFocus, FavoriteStatus};

fn open(state: &mut MainViewState) {
    crate::i18n::init("en");
    for def in crate::adapters::ui::popup::defs::all_defs() {
        state.popups.register_def(def, 1.0);
    }
    state
        .popups
        .open_request(
            &crate::intent::OpenRequest::new(PORT_SCANNER_POPUP_ID, PopupScope::Window)
                .centered()
                .focused(),
            true,
        )
        .unwrap();
}

fn current(state: &MainViewState) -> PortScannerUi {
    read_ui(state.popups.topmost_payload(PORT_SCANNER_POPUP_ID).unwrap())
}

fn show(
    ctx: &egui::Context,
    state: &mut MainViewState,
    read: &EngineRead<'_>,
) -> Vec<(String, egui::Rect)> {
    layer_frame(ctx, state, read, vec![]);
    layer_frame(ctx, state, read, vec![])
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn reopening_starts_on_favorites_and_rechecks_the_system() {
    for reason in [
        PopupCloseReason::OutsideClick,
        PopupCloseReason::Escape,
        PopupCloseReason::Content,
    ] {
        let (mut state, mut session) = crate::state::tests::test_state();
        session.runtime.port_favorites.change(|f| f.add_port(47811));
        let engine = session.borrow_mut();
        let read = engine.read();
        let ctx = tasty_egui_theme::new_context();
        open(&mut state);
        let texts = show(&ctx, &mut state, &read);
        let all = painted_at(&texts, t("port_scanner.tab_all")).unwrap();
        layer_click(&ctx, &mut state, &read, all.center());
        assert_eq!(current(&state).tab, PortsTab::All);
        state.port_favorites_scan = PortScanState::Ready {
            scope: ScanScope::System,
            rows: vec![],
        };
        state.popups.close_with(PORT_SCANNER_POPUP_ID, reason);
        let closed = state.popups.take_closed_queue();
        crate::adapters::ui::popup::kinds::port_scanner_close::on_close_port_scanner_popup(
            &ctx, &mut state, &read, &closed[0],
        );
        open(&mut state);
        let texts = show(&ctx, &mut state, &read);
        assert_eq!(current(&state).tab, PortsTab::Favorites);
        assert!(painted_at(&texts, t("port_scanner.add_placeholder")).is_some());
        assert!(painted_at(&texts, t("port_scanner.search_placeholder")).is_none());
        assert!(matches!(
            state.port_favorites_scan,
            PortScanState::Loading {
                scope: ScanScope::System,
                ..
            }
        ));
    }
}

#[test]
fn empty_favorites_wait_for_a_number_and_enter_keeps_field_focus() {
    let (mut state, mut session) = crate::state::tests::test_state();
    let ctx = tasty_egui_theme::new_context();
    open(&mut state);
    {
        let engine = session.borrow_mut();
        let read = engine.read();
        let texts = show(&ctx, &mut state, &read);
        assert!(matches!(state.port_scan, PortScanState::Idle));
        assert!(matches!(state.port_favorites_scan, PortScanState::Idle));
        let field = painted_at(&texts, t("port_scanner.add_placeholder")).unwrap();
        layer_click(&ctx, &mut state, &read, field.center());
        let focused = ctx.memory(|m| m.focused()).unwrap();
        layer_frame(
            &ctx,
            &mut state,
            &read,
            vec![egui::Event::Text("47811".into())],
        );
        assert_eq!(current(&state).draft, "47811");
        layer_frame(&ctx, &mut state, &read, vec![key(egui::Key::Enter)]);
        show(&ctx, &mut state, &read);
        assert!(current(&state).draft.is_empty());
        assert_eq!(ctx.memory(|m| m.focused()), Some(focused));
    }
    // 앱에서 엔진 요청을 반영한 다음 패스의 사본.
    session.runtime.port_favorites.change(|f| f.add_port(47811));
    let engine = session.borrow_mut();
    let read = engine.read();
    show(&ctx, &mut state, &read);
    assert!(matches!(
        state.port_favorites_scan,
        PortScanState::Loading {
            scope: ScanScope::System,
            ..
        }
    ));
    layer_frame(
        &ctx,
        &mut state,
        &read,
        vec![egui::Event::Text("47811".into())],
    );
    layer_frame(&ctx, &mut state, &read, vec![key(egui::Key::Enter)]);
    let texts = show(&ctx, &mut state, &read);
    assert_eq!(current(&state).draft, "47811");
    assert_eq!(current(&state).duplicate, Some(47811));
    assert!(painted_at(&texts, &t_fmt("port_scanner.add_duplicate", "47811")).is_some());
    assert_eq!(read.port_favorites.len(), 1);
}

#[test]
fn invalid_enter_keeps_the_value() {
    for value in ["", "abc", "0", "65536"] {
        let (mut state, mut session) = crate::state::tests::test_state();
        let ctx = tasty_egui_theme::new_context();
        let engine = session.borrow_mut();
        let read = engine.read();
        open(&mut state);
        let texts = show(&ctx, &mut state, &read);
        let field = painted_at(&texts, t("port_scanner.add_placeholder")).unwrap();
        layer_click(&ctx, &mut state, &read, field.center());
        layer_frame(
            &ctx,
            &mut state,
            &read,
            vec![egui::Event::Text(value.into())],
        );
        layer_frame(&ctx, &mut state, &read, vec![key(egui::Key::Enter)]);
        let texts = show(&ctx, &mut state, &read);
        assert_eq!(current(&state).draft, value);
        assert_eq!(
            painted_at(&texts, t("port_scanner.add_invalid")).is_some(),
            !value.is_empty()
        );
        assert!(matches!(state.port_favorites_scan, PortScanState::Idle));
    }
}

#[test]
fn delete_focus_follows_the_next_then_previous_row_then_field() {
    let mut items = PortFavorites::default();
    let mut state = PortScannerUi::default();
    for port in 1..=3 {
        items.add_port(port);
    }
    for (i, want) in [
        (1, FavoriteFocus::Delete(1)),
        (1, FavoriteFocus::Delete(0)),
        (0, FavoriteFocus::Field),
    ] {
        assert!(matches!(
            state.remove(&items.items, i),
            EngineAction::RemovePortNumberFavorite { .. }
        ));
        assert_eq!(state.focus, Some(want));
        items.items.remove(i);
    }
}

#[test]
fn late_results_stay_in_their_own_slot_and_retry_invalidates_the_other() {
    let (mut state, mut session) = crate::state::tests::test_state();
    let ctx = tasty_egui_theme::new_context();
    let engine = session.borrow_mut();
    let read = engine.read();
    open(&mut state);
    let texts = show(&ctx, &mut state, &read);
    let tasty = painted_at(&texts, t("port_scanner.tab_tasty"))
        .unwrap()
        .center();
    let all = painted_at(&texts, t("port_scanner.tab_all"))
        .unwrap()
        .center();
    layer_click(&ctx, &mut state, &read, tasty);
    let (first, snapshot) = state.port_scan.take_request().unwrap();
    assert!(!snapshot.show_all_system);
    state.port_filter.selected_port = Some(3000);
    state.port_filter.query = "node".into();
    state.port_filter.sort_dir = SortDir::Desc;
    layer_click(&ctx, &mut state, &read, all);
    assert_eq!(state.port_filter.selected_port, None);
    assert_eq!(state.port_filter.query, "node");
    assert_eq!(state.port_filter.sort_dir, SortDir::Desc);
    let (second, snapshot) = state.port_favorites_scan.take_request().unwrap();
    assert!(snapshot.show_all_system);
    layer_click(&ctx, &mut state, &read, tasty);
    assert!(!state.port_scan.accept(&second, Ok(vec![])));
    assert!(state.port_favorites_scan.accept(&second, Ok(vec![])));
    assert!(state.port_scan.accept(&first, Err("unavailable".into())));
    let texts = show(&ctx, &mut state, &read);
    let retry = painted_at(&texts, t("port_scanner.retry"))
        .unwrap()
        .center();
    layer_click(&ctx, &mut state, &read, retry);
    assert!(matches!(
        state.port_scan,
        PortScanState::Loading {
            scope: ScanScope::Tasty,
            ..
        }
    ));
    assert!(matches!(state.port_favorites_scan, PortScanState::Idle));
}

#[test]
fn keyboard_selects_a_tab_and_escape_closes_the_popup() {
    for activation in [egui::Key::Enter, egui::Key::Space] {
        let (mut state, mut session) = crate::state::tests::test_state();
        let ctx = tasty_egui_theme::new_context();
        let engine = session.borrow_mut();
        let read = engine.read();
        open(&mut state);
        let texts = show(&ctx, &mut state, &read);
        let id = |key| click_widget_at(&ctx, painted_at(&texts, t(key)).unwrap().center()).unwrap();
        let favorites = id("port_scanner.tab_favorites");
        let tasty = id("port_scanner.tab_tasty");
        ctx.memory_mut(|m| m.request_focus(favorites));
        layer_frame(&ctx, &mut state, &read, vec![key(egui::Key::Tab)]);
        show(&ctx, &mut state, &read);
        assert_eq!(ctx.memory(|m| m.focused()), Some(tasty));
        layer_frame(&ctx, &mut state, &read, vec![key(activation)]);
        show(&ctx, &mut state, &read);
        assert_eq!(current(&state).tab, PortsTab::Tasty);
        layer_escape(&ctx, &mut state, &read);
        assert!(
            state
                .popups
                .topmost_payload(PORT_SCANNER_POPUP_ID)
                .is_none()
        );
    }
}

#[test]
fn favorite_status_and_detail_follow_listen_only() {
    let mut list = PortFavorites::default();
    list.add_port(3000);
    list.add("::1".parse().unwrap(), 3000, "saved".into());
    let socket = |state| PortRowView {
        port: 3000,
        addr_display: "::1".into(),
        pid: Some(42),
        process_name: Some("node".into()),
        source: SourceTag::Tasty {
            workspace_name: "project".into(),
            tab_name: None,
        },
        state,
        favorited: false,
    };
    let closed = [socket(PortState::Established)];
    let mixed = [socket(PortState::Established), socket(PortState::Listen)];
    for (scan, want) in [
        (FavoriteScan::Pending, FavoriteStatus::Checking),
        (FavoriteScan::Failed, FavoriteStatus::Failed),
        (FavoriteScan::Ready(&closed), FavoriteStatus::Closed),
        (FavoriteScan::Ready(&mixed), FavoriteStatus::Open),
    ] {
        let rows: Vec<_> = build_favorite_rows(&list.items, scan)
            .into_iter()
            .zip(&list.items)
            .map(|(r, item)| r.into_row(&item.label))
            .collect();
        assert!(rows.iter().all(|r| r.status == want));
        assert_eq!(rows[0].detail, "");
        assert_eq!(
            rows[1].detail,
            if want == FavoriteStatus::Open {
                "saved · node · 42 · project"
            } else {
                "saved"
            }
        );
    }
}

#[test]
fn favorites_tab_order_runs_from_header_to_footer() {
    let (mut state, mut session) = crate::state::tests::test_state();
    let ctx = tasty_egui_theme::new_context();
    let engine = session.borrow_mut();
    let read = engine.read();
    open(&mut state);
    let texts = show(&ctx, &mut state, &read);
    let id = |key| click_widget_at(&ctx, painted_at(&texts, t(key)).unwrap().center()).unwrap();
    let title = painted_at(&texts, t("port_scanner.title")).unwrap();
    let side = ControlSize::Md.height(&theme::theme());
    let mut header = ctx.viewport(|vp| {
        vp.prev_pass
            .widgets
            .layers()
            .flat_map(|(_, v)| v.iter())
            .filter(|w| {
                w.sense.senses_click()
                    && w.rect.size() == egui::Vec2::splat(side)
                    && w.rect.left() > title.right()
                    && w.rect.y_range().contains(title.center().y)
            })
            .map(|w| (w.rect.left(), w.id))
            .collect::<Vec<_>>()
    });
    header.sort_by(|a, b| a.0.total_cmp(&b.0));
    header.dedup_by_key(|i| i.1);
    assert_eq!(header.len(), 2, "{header:?}");
    let order = [
        header[1].1,
        id("port_scanner.tab_favorites"),
        id("port_scanner.tab_tasty"),
        id("port_scanner.tab_all"),
        id("port_scanner.add_placeholder"),
        id("port_scanner.close"),
    ];
    ctx.memory_mut(|m| m.request_focus(header[0].1));
    for (i, expected) in order.into_iter().enumerate() {
        layer_frame(&ctx, &mut state, &read, vec![key(egui::Key::Tab)]);
        show(&ctx, &mut state, &read);
        assert_eq!(ctx.memory(|m| m.focused()), Some(expected), "Tab {i}");
    }
}

#[test]
fn pending_and_failed_draw_their_own_words_without_an_idle_dot() {
    use crate::adapters::ui::popup::key_input::window_input_test_support::{
        layer_pass, painted_texts,
    };
    let (mut state, mut session) = crate::state::tests::test_state();
    session.runtime.port_favorites.change(|f| f.add_port(47811));
    let ctx = tasty_egui_theme::new_context();
    let engine = session.borrow_mut();
    let read = engine.read();
    open(&mut state);
    show(&ctx, &mut state, &read);
    for label in ["port_scanner.state_checking", "port_scanner.state_failed"] {
        if label.ends_with("failed") {
            state.port_favorites_scan = PortScanState::Failed("test".into());
        }
        let out = layer_pass(&ctx, &mut state, &read, vec![]);
        let texts = painted_texts(&out);
        assert!(painted_at(&texts, t(label)).is_some());
        assert!(painted_at(&texts, t("port_scanner.state_closed")).is_none());
        let idle = theme::theme().status_dot_idle().to_egui();
        assert!(
            !out.shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Circle(c) if c.fill==idle))
        );
    }
}

#[test]
fn changing_tabs_discards_the_dropdown_draft_but_keeps_table_settings() {
    let ctx = tasty_egui_theme::new_context();
    let mut out = ctx.run_pass(Default::default(), |ctx| {
        ctx.root_ui(|ui| {
            let mut filter = FilterState {
                selected_port: Some(3000),
                visible_states: HashSet::from([PortState::Established]),
                ..Default::default()
            };
            filter.columns.set(ColumnId::Process, false);
            for popup in [
                egui::Id::unique(STATE_FILTER_POPUP_ID),
                egui::Id::unique(COLUMN_CHOOSER_POPUP_ID).with(ui.layer_id()),
            ] {
                let mut state = PortScannerUi {
                    tab: PortsTab::Tasty,
                    open_state_filter: Some(HashSet::from([PortState::Listen])),
                    ..Default::default()
                };
                egui::Popup::open_id(ctx, popup);
                state.switch(ui, &mut filter, PortsTab::All);
                assert!(!egui::Popup::is_id_open(ctx, popup));
                assert!(state.open_state_filter.is_none());
                assert_eq!(filter.selected_port, None);
                assert!(!filter.columns.is_visible(ColumnId::Process));
                assert_eq!(
                    filter.visible_states,
                    HashSet::from([PortState::Established])
                );
            }
        });
    });
    out.textures_delta.clear();
}
