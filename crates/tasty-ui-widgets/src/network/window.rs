use super::*;
use crate::{CenterState, GraphView, PluginsHeaderTab};
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NetworkTab {
    #[default]
    Configure,
    Nodes,
    Resources,
}
pub const TABS: [NetworkTab; 3] = [
    NetworkTab::Configure,
    NetworkTab::Nodes,
    NetworkTab::Resources,
];

#[derive(Clone, Copy, Default)]
pub struct NetworkPreview<'a> {
    pub hover_tab: Option<NetworkTab>,
    pub focus_tab: Option<NetworkTab>,
    pub focused_field: Option<usize>,
    pub list_focused: bool,
    pub card_focus: Option<&'a str>,
    pub still: bool,
}
#[derive(Clone, Copy)]
pub struct NetworkWindow<'a> {
    pub copy: NetworkWindowCopy<'a>,
    pub graph: &'a NetworkGraph,
    pub reach: Option<&'a ReachMap>,
    pub budgets: &'a BudgetMap,
    pub role: NetworkRole,
    pub read: &'a NetworkRead,
    pub running: Option<&'a str>,
    pub attempt: Option<&'a FailedAttempt>,
    pub os_close: bool,
    pub preview: NetworkPreview<'a>,
}
#[derive(Clone)]
pub struct NetworkWindowState {
    pub tab: NetworkTab,
    pub selected: Option<String>,
    pub fields: [String; 2],
    pub view: MapView,
    pub drilled: bool,
    pub current: GraphView,
    pub attempt: GraphView,
    pub focus_header: bool,
    pub(super) jump: bool,
    pub(super) turn: bool,
    pub(super) submitted: bool,
    pub(super) running: bool,
    pub(super) covered: bool,
    configure_focus: Option<egui::Id>,
    pub(super) last_resource: Option<String>,
}
impl Default for NetworkWindowState {
    fn default() -> Self {
        Self {
            tab: NetworkTab::Configure,
            selected: None,
            fields: LIMITS.map(|l| l.initial.to_string()),
            view: MapView::Current,
            drilled: false,
            current: GraphView::default(),
            attempt: GraphView::default(),
            focus_header: false,
            jump: false,
            turn: false,
            submitted: false,
            running: false,
            covered: false,
            configure_focus: None,
            last_resource: None,
        }
    }
}
#[derive(Default)]
pub struct NetworkWindowOutput {
    pub configure: Option<ConfigureRequest>,
    pub retry_read: bool,
    pub copy_id: Option<String>,
    pub close: bool,
    pub header: Option<Rect>,
    pub tabs: Vec<Rect>,
    pub close_rect: Option<Rect>,
    pub configure_rect: Option<Rect>,
    pub fields: Vec<Rect>,
    pub canvas: Option<Rect>,
    pub counts: Vec<(ReachKind, Rect)>,
    pub jump_rect: Option<Rect>,
    pub turn_rect: Option<Rect>,
    pub retry_rect: Option<Rect>,
}
pub fn network_window(
    ui: &mut Ui,
    t: &Theme,
    rect: Rect,
    v: NetworkWindow<'_>,
    s: &mut NetworkWindowState,
) -> NetworkWindowOutput {
    let h = rect.with_max_y(rect.top() + t.network_header_height().value());
    let body = rect.with_min_y(h.bottom());
    let narrow = rect.width() < t.network_narrow_below().value();
    let mut out = NetworkWindowOutput {
        header: Some(h),
        ..Default::default()
    };
    // egui는 위젯을 그리기 전에 Esc로 포커스를 해제한다. 상세가 열려 있으면
    // 원래 위젯에서 키를 처리하고, 그래프 밖의 입력 칸과 탭은 포커스를 유지한다.
    if s.tab == NetworkTab::Configure
        && s.selected.is_some()
        && ui.is_enabled()
        && ui.input(|i| i.key_pressed(Key::Escape))
        && let Some(id) = s.configure_focus
        && ui.memory(|m| m.focused().is_none() && m.had_focus_last_frame(id))
        && let Some(r) = ui.ctx().read_response(id)
        && r.layer_id == ui.layer_id()
        && rect.contains(r.rect.center())
    {
        r.request_focus();
    }
    let close = header(ui, t, h, v, s, &mut out);
    let c = v.copy;
    if v.attempt.and_then(|a| a.graph.as_ref()).is_none() {
        s.view = MapView::Current;
    }
    if let Some(id) = &s.selected
        && !v.graph.nodes.iter().any(|n| node_key(n) == *id)
        && !v
            .attempt
            .and_then(|a| a.graph.as_ref())
            .is_some_and(|g| g.nodes.iter().any(|n| node_key(n) == *id))
    {
        s.selected = None;
        s.drilled = false;
    }
    if body.is_positive() {
        let mut u = child(ui, body, s.tab);
        let ui = &mut u;
        ui.spacing_mut().item_spacing = vec2(t.spacing_sm.value(), t.spacing_sm.value());
        ui.painter().rect_filled(body, 0., t.bg_panel().to_egui());
        match v.read {
            NetworkRead::Loading => {
                CenterState::loading(c.reading).show_in(ui, t, body);
            }
            NetworkRead::Error(reason) => {
                out.retry_read = CenterState::error(c.read_error)
                    .sub_line(Some(reason))
                    .action(c.retry, None)
                    .show_in(ui, t, body)
                    .action_clicked;
            }
            NetworkRead::Ready if v.role != NetworkRole::Master => {
                CenterState::empty(tasty_icons::NETWORK, c.not_master_title)
                    .sub_line(Some(&c.format(c.not_master_body, &[c.role(v.role)])))
                    .show_in(ui, t, body);
            }
            NetworkRead::Ready => match s.tab {
                NetworkTab::Configure => configure::show(ui, t, v, s, narrow, &mut out),
                NetworkTab::Nodes => nodes::show(ui, t, v, s, narrow, &mut out),
                NetworkTab::Resources => resources::show(ui, t, v, s, narrow),
            },
        }
    }
    if !v.os_close {
        let mut u = child(ui, close, "close");
        let r = IconButton::new().show(&mut u, t, &|u, r, color| {
            tasty_icons::CLOSE.image(r.height(), color).paint_at(u, r)
        });
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, c.close));
        out.close_rect = Some(r.rect);
        out.close = r.on_hover_text(c.close).clicked();
    }
    s.configure_focus = ui.memory(|m| m.focused());
    out
}
fn header(
    ui: &mut Ui,
    t: &Theme,
    h: Rect,
    v: NetworkWindow<'_>,
    s: &mut NetworkWindowState,
    out: &mut NetworkWindowOutput,
) -> Rect {
    let c = v.copy;
    ui.painter().rect_filled(h, 0., t.bg_sidebar().to_egui());
    ui.painter().hline(
        h.x_range(),
        h.bottom() - t.border_width.value() * 0.5,
        Stroke::new(t.border_width.value(), t.separator.to_egui_premultiplied()),
    );
    let side = ControlSize::Md.height(t);
    let right = h.right() - t.network_header_pad_right().value();
    let close = Rect::from_center_size(
        pos2(right - side * 0.5, h.center().y),
        egui::Vec2::splat(side),
    );
    let pad = (t.focus_ring_width + crate::control_ring_gap(t) + t.border_width).value();
    let area = h
        .with_min_x(h.left() + t.network_header_pad_left().value() - pad)
        .with_max_x(
            if v.os_close {
                right
            } else {
                close.left() - t.spacing_sm.value()
            } + pad,
        );
    let mut u = child(ui, area, "header");
    let tabs = [c.tab_configure, c.tab_nodes, c.tab_network]
        .into_iter()
        .enumerate()
        .map(|(i, label)| PluginsHeaderTab {
            label,
            count: None,
            danger: false,
            selected: s.tab == TABS[i],
        })
        .collect::<Vec<_>>();
    egui::ScrollArea::horizontal()
        .scroll_source(tasty_egui_theme::NO_DRAG_SCROLL)
        .auto_shrink([false, false])
        .show(&mut u, |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = t.spacing_sm.value();
                ui.add_space(pad);
                let painter = ui.painter_at(area);
                crate::plugins::plugins_header::segment_group(
                    ui,
                    t,
                    tasty_icons::NETWORK,
                    t.network_header_glyph().to_egui(),
                    c.title,
                    &tabs,
                    |i, r| {
                        let tab = TABS[i];
                        out.tabs.push(r.rect);
                        r.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Tab, true, tabs[i].label)
                        });
                        if i == 0 && std::mem::take(&mut s.focus_header) {
                            r.request_focus()
                        }
                        if r.clicked() {
                            s.tab = tab;
                            r.request_focus();
                        }
                        if v.preview.hover_tab == Some(tab) && s.tab != tab {
                            painter.rect_filled(
                                r.rect,
                                t.corner_radius.value(),
                                t.overlay_hover().to_egui_premultiplied(),
                            );
                        }
                        if r.has_focus() || v.preview.focus_tab == Some(tab) {
                            if !r.has_focus() {
                                crate::paint_control_ring(
                                    &painter,
                                    t,
                                    r.rect,
                                    t.corner_radius.value(),
                                    crate::control_ring_gap(t),
                                    t.border_focus().to_egui(),
                                );
                            }
                            if r.gained_focus()
                                || v.preview.focus_tab == Some(tab) && !area.contains_rect(r.rect)
                            {
                                r.scroll_to_me(Some(Align::Center));
                            }
                        }
                    },
                );
                ui.add_space(pad);
            });
        });
    close
}
