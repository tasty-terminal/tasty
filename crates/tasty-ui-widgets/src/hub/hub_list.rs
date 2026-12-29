//! Tasty Hub의 목록 틀. 테마 목록과 플러그인 목록이 같은 함수를 부른다.
//! 검색 칸과 쪽 이동은 결과 위의 한 줄에 있어, 아래 목록이 스피너나 안내로 바뀌어도 움직이지 않는다.
//! 문구·네트워크는 호출자가 맡고, 닫혀 있는 동안에는 찾기 버튼만 보인다.

use egui::{Align, Layout, Rect, UiBuilder, pos2, vec2};
use tasty_type_appearance::theme::Theme;

use crate::{
    Button, ButtonVariant, CenterState, ControlSize, IconButton, Input, hover_tooltip_above_end,
};

pub(crate) const BUTTON: ControlSize = ControlSize::Sm;

/// 틀의 고정 문구.
#[derive(Clone, Copy)]
pub struct HubListLabels<'a> {
    pub intro: &'a str,
    pub find: &'a str,
    pub search_placeholder: &'a str,
    pub loading: &'a str,
    pub no_match_title: &'a str,
    pub no_match_hint: &'a str,
    pub empty_title: &'a str,
    pub load_failed: &'a str,
    pub try_again: &'a str,
    pub previous_page: &'a str,
    pub next_page: &'a str,
}

/// 검색 칸 아래에 놓이는 것.
#[derive(Clone, Copy)]
pub enum HubListContent<'a> {
    Loading,
    /// 검색 결과가 없다.
    NoMatch,
    /// hub에 항목이 하나도 없다.
    Empty,
    Failed {
        reason: &'a str,
        /// 실패 안내 아래에 가운데로 놓는 한 줄.
        note: Option<&'a str>,
    },
    /// 행은 호출자가 그린다.
    List,
}

/// 쪽 이동. 한 쪽뿐이면 그리지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubPager {
    pub page: u32,
    pub pages: u32,
    /// 이전 쪽 버튼을 누를 수 있다.
    pub previous: bool,
    /// 다음 쪽 버튼을 누를 수 있다.
    pub next: bool,
}

impl HubPager {
    /// 첫 쪽과 마지막 쪽에서만 그 방향의 버튼을 끈다.
    pub fn new(page: u32, pages: u32) -> Self {
        Self {
            page,
            pages,
            previous: page > 1,
            next: page < pages,
        }
    }
}

pub(crate) struct HubListView<'a> {
    /// 호출한 화면의 구역 제목. 글자 모양은 그 화면의 다른 제목을 따른다.
    pub heading: egui::RichText,
    pub labels: HubListLabels<'a>,
    /// 설명을 설정 창의 정보 안내 줄로 그린다. 거짓이면 caption 이다.
    pub settings_note: bool,
    /// `None`이면 아직 찾지 않았다. 제목·찾기 버튼·설명만 보인다.
    pub content: Option<HubListContent<'a>>,
    pub empty_glyph: tasty_icons::Icon,
    pub pager: HubPager,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubListAction {
    Find,
    Search,
    Page(u32),
    Retry,
}

/// 틀을 그리고 누른 것을 돌려준다. 목록이면 `rows`가 구분선 사이의 행을 그린다.
pub(crate) fn hub_list<A: From<HubListAction>>(
    ui: &mut egui::Ui,
    theme: &Theme,
    view: HubListView<'_>,
    query: &mut String,
    rows: impl FnOnce(&mut egui::Ui) -> Option<A>,
) -> Option<A> {
    let focus_search = ui.scope_id().with("hub_list_focus_search");
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = theme.spacing_sm.value();
        let Some(content) = view.content else {
            let found = closed(ui, theme, view.heading, &view.labels, view.settings_note);
            if found {
                ui.data_mut(|d| d.insert_temp(focus_search, true));
            }
            return found.then(|| HubListAction::Find.into());
        };
        ui.add(egui::Label::new(view.heading).selectable(false));
        let focus = ui.data_mut(|d| d.remove_temp::<bool>(focus_search)) == Some(true);
        let labels = &view.labels;
        let toolbar = toolbar(ui, theme, labels, view.pager, query, focus);
        let shown = match content {
            HubListContent::Loading => {
                CenterState::loading(labels.loading).show(ui, theme, None);
                None
            }
            HubListContent::NoMatch => {
                CenterState::empty(tasty_icons::SEARCH, labels.no_match_title)
                    .sub_line(Some(labels.no_match_hint))
                    .show(ui, theme, None);
                None
            }
            HubListContent::Empty => {
                CenterState::empty(view.empty_glyph, labels.empty_title).show(ui, theme, None);
                None
            }
            HubListContent::Failed { reason, note } => {
                let retry = CenterState::error(labels.load_failed)
                    .sub_line(Some(reason))
                    .action(labels.try_again, None)
                    .show(ui, theme, None)
                    .action_clicked;
                if let Some(note) = note {
                    ui.vertical_centered(|ui| ui.label(caption(theme, note)));
                }
                retry.then(|| HubListAction::Retry.into())
            }
            HubListContent::List => {
                ui.spacing_mut().item_spacing.y = 0.0;
                hub_rule(ui, theme);
                rows(ui)
            }
        };
        toolbar.map(A::from).or(shown)
    })
    .inner
}

/// 행 왼쪽에 그리는 것. 한 변의 길이와 그리기다.
pub(crate) type HubRowLead<'a> = (f32, &'a dyn Fn(&mut egui::Ui));
/// 행 아래에 그리는 것. 거기서 누른 것을 돌려준다.
pub(crate) type HubRowBelow<'a, A> = &'a mut dyn FnMut(&mut egui::Ui) -> Option<A>;

/// 행 하나. 글은 왼쪽, 버튼이나 진행 표시는 오른쪽 `actions_w`에 세로 가운데로 놓고 아래에 `below`와 구분선을 둔다.
/// `text`는 글 열의 폭을 받아 그린다. `lead`는 글 앞 표식의 폭과 그리기다.
pub(crate) fn hub_row<A>(
    ui: &mut egui::Ui,
    theme: &Theme,
    lead: Option<HubRowLead<'_>>,
    actions_w: f32,
    text: impl FnOnce(&mut egui::Ui, f32),
    actions: impl FnOnce(&mut egui::Ui) -> Option<A>,
    below: Option<HubRowBelow<'_, A>>,
) -> Option<A> {
    ui.add_space(theme.spacing_sm.value());
    let top = ui.cursor().min;
    let width = ui.available_width();
    let gap = theme.spacing_md.value();
    let lead_w = lead.map_or(0.0, |(side, _)| side + gap);
    let text_w = (width - lead_w - actions_w - gap).max(0.0);
    let mut column = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_size(
                pos2(top.x + lead_w, top.y),
                vec2(text_w, 0.0),
            ))
            .layout(Layout::top_down(Align::Min)),
    );
    column.spacing_mut().item_spacing.y = theme.label_detail_gap.value();
    text(&mut column, text_w);
    let lead_side = lead.map_or(0.0, |(side, _)| side);
    let height = column
        .min_rect()
        .height()
        .max(BUTTON.height(theme))
        .max(lead_side);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    if let Some((side, draw)) = lead {
        let at = Rect::from_min_size(
            pos2(rect.left(), rect.center().y - side * 0.5),
            vec2(side, side),
        );
        draw(&mut ui.new_child(UiBuilder::new().max_rect(at)));
    }
    let mut buttons = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                pos2(rect.right() - actions_w, rect.top()),
                rect.max,
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    buttons.spacing_mut().item_spacing.x = theme.spacing_xs.value();
    let mut action = actions(&mut buttons);
    if let Some(below) = below {
        ui.add_space(theme.spacing_xs.value());
        action = action.or(below(ui));
    }
    ui.add_space(theme.spacing_sm.value());
    hub_rule(ui, theme);
    action
}

/// 찾기 버튼은 제목 줄에 둔다. 마법사의 단계를 열었을 때 스크롤하지 않아도 보인다.
fn closed(
    ui: &mut egui::Ui,
    theme: &Theme,
    heading: egui::RichText,
    labels: &HubListLabels<'_>,
    settings_note: bool,
) -> bool {
    let search = |ui: &mut egui::Ui, rect: Rect, color: egui::Color32| {
        tasty_icons::SEARCH
            .image(rect.height(), color)
            .paint_at(ui, rect);
    };
    let size = vec2(ui.available_width(), BUTTON.height(theme));
    let clicked = ui
        .allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_md.value();
            let clicked = Button::new(labels.find)
                .variant(ButtonVariant::Secondary)
                .size(BUTTON)
                .leading_icon(&search)
                .leading_icon_size(theme.icon_glyph_size_xs)
                .show(ui, theme)
                .clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(heading).selectable(false).truncate());
            });
            clicked
        })
        .inner;
    if settings_note {
        crate::settings_info_note(ui, theme, labels.intro);
    } else {
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width().min(theme.measure_md.value()));
            ui.label(caption(theme, labels.intro));
        });
    }
    clicked
}

fn toolbar(
    ui: &mut egui::Ui,
    theme: &Theme,
    labels: &HubListLabels<'_>,
    pager: HubPager,
    query: &mut String,
    focus: bool,
) -> Option<HubListAction> {
    let height = theme
        .input_height()
        .value()
        .max(ControlSize::Md.height(theme));
    let size = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
        let mut action = None;
        let (page, pages) = (pager.page, pager.pages);
        if pages > 1 {
            if step(
                ui,
                theme,
                tasty_icons::CHEVRON_RIGHT,
                labels.next_page,
                pager.next,
            ) {
                action = Some(HubListAction::Page(page + 1));
            }
            ui.add(
                egui::Label::new(caption(theme, &format!("{page} / {pages}")).monospace())
                    .selectable(false),
            );
            if step(
                ui,
                theme,
                tasty_icons::CHEVRON_LEFT,
                labels.previous_page,
                pager.previous,
            ) {
                action = Some(HubListAction::Page(page - 1));
            }
            ui.add_space((theme.spacing_sm - theme.spacing_xs).value());
        }
        let icon = |ui: &mut egui::Ui, rect: Rect, color: egui::Color32| {
            tasty_icons::SEARCH
                .image(rect.height(), color)
                .paint_at(ui, rect);
        };
        let field = Input::new()
            .icon(&icon)
            .icon_size(theme.icon_glyph_size_sm)
            .placeholder(labels.search_placeholder)
            .show(ui, theme, query);
        if focus {
            field.request_focus();
        }
        // 한 줄 입력은 Enter에 포커스를 놓는다. 이어서 다시 검색할 수 있게 돌려준다.
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            field.request_focus();
            action = Some(HubListAction::Search);
        }
        action
    })
    .inner
}

fn step(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: tasty_icons::Icon,
    label: &str,
    enabled: bool,
) -> bool {
    let response =
        IconButton::new()
            .enabled(enabled)
            .stepper(true)
            .show(ui, theme, &|ui, rect, color| {
                icon.image(rect.height(), color).paint_at(ui, rect);
            });
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled && ui.is_enabled(), label)
    });
    hover_tooltip_above_end(ui, theme, &response, label);
    response.clicked()
}

/// 구분선 한 줄. 호출자가 앞 내용과 이 영역 사이에도 쓴다.
pub fn hub_rule(ui: &mut egui::Ui, theme: &Theme) {
    let width = theme.border_width.value();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), width), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, theme.separator.to_egui_premultiplied());
}

/// 한 줄에 두고 넘치면 말줄임한다. 잘린 글자는 hover로 전체를 보인다.
pub(crate) fn one_line(ui: &mut egui::Ui, text: egui::RichText, width: f32) {
    ui.scope(|ui| {
        ui.set_max_width(width.max(0.0));
        ui.add(egui::Label::new(text).selectable(false).truncate());
    });
}

pub(crate) fn text_width(ui: &egui::Ui, text: &egui::RichText) -> f32 {
    egui::WidgetText::from(text.clone())
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x
}

pub(crate) fn caption(theme: &Theme, text: &str) -> egui::RichText {
    egui::RichText::new(text)
        .size(theme.font_size_caption.value())
        .color(theme.text_muted().to_egui())
}
