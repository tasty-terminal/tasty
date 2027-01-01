use super::*;
use crate::catalog::components::primitives::painted;
use tasty_dag_layout::LayoutConfig;

fn kind(s: &Sample, id: &str) -> ReachKind {
    judge(
        s.graph
            .nodes
            .iter()
            .find(|m| m.id.as_deref() == Some(id))
            .unwrap(),
        Some(&s.reach),
    )
    .kind
}
#[test]
fn third_failure_blocks_descendant_then_one_round_recovers_both() {
    let mut s = initial();
    s.down.insert(HUB.into());
    let before = topology(&s.graph).layout(&Default::default());
    for _ in 0..2 {
        s.round();
        assert_eq!(kind(&s, HUB), ReachKind::Retry);
        assert_eq!(kind(&s, RENDER), ReachKind::Ok);
    }
    s.round();
    let list = machines(&s.graph);
    let counts = tally(&list, Some(&s.reach));
    assert_eq!(counts[0].1, [DESK]);
    assert_eq!(counts[1].1, [HUB, LAPTOP]);
    assert_eq!(counts[2].1, [RENDER]);
    assert_eq!(
        s.reach[RENDER].as_ref().unwrap().behind.as_deref(),
        Some(HUB)
    );
    s.down.remove(HUB);
    s.round();
    let counts = tally(&list, Some(&s.reach));
    assert_eq!(counts[0].1, [DESK, HUB, RENDER]);
    assert_eq!(counts[1].1, [LAPTOP]);
    assert!(counts[2].1.is_empty());
    assert_eq!(before, topology(&s.graph).layout(&Default::default()));
}
#[test]
fn configure_only_once_on_master_and_keep_last_good_on_failure() {
    let mut s = initial();
    let initial = s.clone();
    s.role = NetworkRole::Leaf;
    s.configure();
    assert!(s.run.is_none());
    s.role = NetworkRole::Master;
    s.configure();
    let id = s.run.clone();
    s.configure();
    assert_eq!(s.run, id);
    s.fail_next = true;
    s.finish();
    assert_eq!(s.graph, initial.graph);
    assert_eq!(s.reach, initial.reach);
    assert_ne!(
        s.attempt.as_ref().unwrap().graph.as_ref(),
        Some(&initial.graph)
    );
    s.configure();
    s.finish();
    assert!(s.attempt.is_none());
    assert_eq!(kind(&s, DESK), ReachKind::First);
    assert_eq!(kind(&s, RENDER), ReachKind::Ok);
    s.reach.clear();
    s.round();
    assert_eq!(kind(&s, DESK), ReachKind::Ok);
}
#[test]
fn independent_ledger_failure_and_recovery() {
    let mut s = initial();
    let before = s.budgets[DESK].values().cloned();
    s.budget_down = true;
    s.round();
    assert_eq!(s.budgets[DESK].values(), before.as_ref());
    assert_eq!(budget_state(s.budgets.get(DESK)), BudgetState::Stale);
    assert_eq!(kind(&s, DESK), ReachKind::Ok);
    assert_ne!(s.budgets[HUB].values().unwrap().at, before.unwrap().at);
    s.budget_down = false;
    s.load();
    assert_eq!(budget_state(s.budgets.get(DESK)), BudgetState::Ok);
    assert_eq!(
        axis_use(Resource::Cpu, s.budgets[DESK].values().unwrap().cpu)
            .over
            .as_deref(),
        Some("1")
    );
}
#[test]
fn aliases_unknown_targets_and_failed_links() {
    let s = multipath();
    let list = machines(&s.graph);
    assert_eq!(list.len(), 5);
    assert_eq!(list.last().unwrap().names.len(), 2);
    assert_eq!(path_to(&list, RENDER).unwrap(), [MASTER, HUB, RENDER]);
    let graph = unidentified().graph;
    assert_eq!(machines(&graph).len(), 7);
    assert_eq!(kind(&failed_link(), RENDER), ReachKind::Ok);
    assert_eq!(kind(&results(), REJECTED), ReachKind::Outside);
}
#[test]
fn topology_keeps_all_cards_and_routes_in_frame() {
    let cfg = LayoutConfig {
        layer_gap: tasty_themes::mocha_fallback().network_layer_gap(),
        ..Default::default()
    };
    for s in [
        initial(),
        many(),
        cycle(),
        multipath(),
        unidentified(),
        failed_link(),
        results(),
        unconfigured(),
    ] {
        let g = topology(&s.graph);
        let layout = g.layout(&cfg);
        assert_eq!(layout.nodes.len(), machines(&s.graph).len());
        for (i, n) in layout.nodes.iter().enumerate() {
            assert!(
                n.x + cfg.node_size.0 <= layout.width && n.y + cfg.node_size.1 <= layout.height
            );
            for m in &layout.nodes[..i] {
                assert!(n.layer != m.layer || (n.x - m.x).value().abs() >= cfg.node_size.0.value());
            }
        }
        for e in &layout.edges {
            for &(x, y) in &e.points {
                assert!(
                    (0.0..=layout.width.value()).contains(&x.value())
                        && (0.0..=layout.height.value()).contains(&y.value())
                );
            }
        }
    }
}
#[test]
fn frame_sizes_and_menu_position() {
    let th = tasty_themes::mocha_fallback();
    assert_eq!(Size::Full.size(&th), vec2(880., 560.));
    assert_eq!(Size::Minimum.size(&th), vec2(640., 360.));
    assert_eq!(Size::Narrow.size(&th).x, 400.);
    assert_eq!(th.network_narrow_below().value(), 560.);
    let (rows, index) = tools();
    assert_eq!(rows.len(), 12);
    assert_eq!(rows[index - 1].0, "remote_tool.tools_menu_item");
    assert_eq!(rows[index].0, "network_window.tools_menu_item");
}
#[test]
fn window_copy_and_controls_fit_in_every_language() {
    for th in themes() {
        for lang in tasty_i18n::BUILTIN_CODES {
            let c = copy(Some(lang));
            assert_ne!(c.reach_none, c.reach_unknown);
            for size in [Size::Full, Size::Minimum, Size::Narrow] {
                for tab in TABS {
                    let mut out = NetworkWindowOutput::default();
                    let mut state = NetworkWindowState::default();
                    state.tab = tab;
                    let win = Win {
                        size,
                        lang: Some(lang),
                        tab,
                        ..Default::default()
                    };
                    let sample = hub_down();
                    let mut rect = Rect::NOTHING;
                    let p = painted::paint(|ui| {
                        rect = Rect::from_min_size(ui.cursor().min, size.size(&th));
                        out = win.paint(ui, &th, rect, &sample, &mut state, true);
                    });
                    assert!(
                        p.id_clashes().is_empty(),
                        "{lang} {tab:?} {:?}",
                        p.id_clashes()
                    );
                    assert_eq!(out.tabs.len(), 3);
                    assert!(rect.contains_rect(out.close_rect.unwrap()));
                    for r in out
                        .fields
                        .iter()
                        .chain(out.configure_rect.iter())
                        .chain(out.counts.iter().map(|(_, r)| r))
                    {
                        assert!(
                            rect.left() <= r.left() && rect.right() >= r.right(),
                            "{lang} {tab:?} {r:?} {rect:?}"
                        );
                    }
                    if tab == NetworkTab::Resources {
                        assert!(p.texts.iter().any(|s| s.text.contains("3 / 8")));
                        assert!(p.texts.iter().any(|s| s.text.contains("6 / 16 GiB")));
                    }
                }
            }
        }
    }
}
#[test]
fn no_status_in_all_four_live_modes() {
    for (mode, count) in [
        (Status::Null, 4),
        (Status::Undefined, 4),
        (Status::Empty, 4),
        (Status::Missing, 1),
    ] {
        let s = initial();
        let list = machines(&s.graph);
        let map = s.variant(mode);
        assert_eq!(tally(&list, map.as_ref())[5].1.len(), count);
    }
}
mod interactions;
