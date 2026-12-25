//! 저장 칸에 저장하는 화면.

use std::collections::BTreeSet;
use std::fmt;

use egui::{Align, Layout, Rect, UiBuilder, vec2};
use tasty_type_appearance::theme::Theme;

use super::parts::{block, head, status_line};
use super::results::{HubNotSaved, HubReason, saved_body};
use super::slots::{HubSlot, HubSlotState, sentences};
use crate::controls::focus_ring::{
    control_ring_color, control_ring_gap, paint_control_ring, shows_focus,
};
use crate::settings::settings_share::export::picker;
use crate::settings::settings_share::parts::{
    Face, Hidden, Notice, Screen, ScreenAction, ScreenFocus, text,
};
use crate::{Ground, Input, ShareCopy, SharePage, ShareTone, ShareWait};

/// 저장 칸에 이미 있는 섹션을 어떻게 할지.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HubSaveMode {
    /// 고른 섹션만 쓰고 나머지는 남긴다.
    #[default]
    Overwrite,
    /// 칸을 비우고 고른 섹션만 저장한다.
    New,
}

/// 화면에서 사용자가 바꾸는 것.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct HubSaveForm {
    /// 고른 섹션의 id.
    pub selected: BTreeSet<String>,
    pub mode: HubSaveMode,
    pub name: String,
}

/// 이름은 뺀다.
impl fmt::Debug for HubSaveForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubSaveForm")
            .field("selected", &self.selected)
            .field("mode", &self.mode)
            .field("name", &(!self.name.is_empty()).then_some(Hidden))
            .finish()
    }
}

/// 저장 화면의 맨 위에 하나만 놓이는 알림. 다시 저장할 때까지 남는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubSaveNotice {
    /// 저장했는지 확인하지 못했다. 까닭을 모르면 칸의 지금 모양을 말한다.
    Unsure(Option<HubReason>),
    /// 저장하지 않은 것이 확실하다.
    NotSaved(HubNotSaved),
    /// 저장할 수 없어 선택을 뺀 섹션.
    LeftOut(Vec<String>),
    /// 저장 칸의 상한을 넘은 크기.
    TooLarge(String),
    /// 화면을 연 뒤에 칸의 내용이 바뀌었다.
    Conflict(HubSlotDiff),
    /// 화면을 연 뒤에 칸이 비워졌다.
    Emptied,
}

/// 화면이 보이던 내용과 최신 내용에서 달라진 섹션. 둘 가운데 하나라도 읽을 수 없으면 비어 있다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HubSlotDiff {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

/// 화면이 지금 어느 때인지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubSaveStep {
    /// 고르고 있다.
    Choose,
    /// 팝업이 화면을 덮고 있다. 포커스는 팝업이 닫힌 뒤에 정한다.
    Covered,
    Saving(ShareWait),
    /// 이번 프레임에 알림이 나왔다. 맨 위로 올리고 포커스를 정한다.
    Told,
    /// 이번 프레임에 질문을 취소하고 돌아왔다.
    Canceled,
}

pub struct HubSaveView<'a> {
    /// 화면이 보이는 칸의 상태.
    pub slot: &'a HubSlot,
    /// Hub 암호가 켜져 있다.
    pub encrypted: bool,
    pub step: HubSaveStep,
    pub notice: Option<&'a HubSaveNotice>,
    /// 화면을 새로 열 때마다 다른 값.
    pub session: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubSavePress {
    Back,
    Save,
    /// 페이지로 돌아가 목록을 다시 읽는다.
    Refresh,
}

/// 이름의 상한.
const NAME_MAX: usize = 32;

/// 저장한 뒤의 섹션을 덮어쓴 것, 더한 것, 남긴 것, 지운 것으로 나눈다.
fn outcome(
    now: &[String],
    selected: &BTreeSet<String>,
    mode: HubSaveMode,
) -> [(&'static str, Vec<String>); 4] {
    let (written, rest): (Vec<_>, Vec<_>) =
        now.iter().cloned().partition(|id| selected.contains(id));
    let added = selected.iter().filter(|id| !now.contains(id));
    let (kept, removed) = match mode {
        HubSaveMode::Overwrite => (rest, Vec::new()),
        HubSaveMode::New => (Vec::new(), rest),
    };
    [
        ("settings.hub.result_overwritten", written),
        ("settings.hub.result_added", added.cloned().collect()),
        ("settings.hub.result_kept", kept),
        (REMOVED, removed),
    ]
}

const REMOVED: &str = "settings.hub.result_removed";

impl HubSlotState {
    /// 칸의 내용을 읽을 수 없어 비우고 저장하는 것만 된다. 있으면 그 까닭의 키다.
    fn only_new(&self) -> Option<&'static str> {
        match self {
            Self::Newer => Some("settings.hub.mode_newer"),
            Self::Damaged => Some("settings.hub.mode_damaged"),
            _ => None,
        }
    }

    /// 사용자가 `chosen`을 골랐을 때 실제로 쓰는 방식.
    pub fn save_mode(&self, chosen: HubSaveMode) -> HubSaveMode {
        match self.only_new() {
            Some(_) => HubSaveMode::New,
            None => chosen,
        }
    }

    fn sections(&self) -> &[String] {
        match self {
            Self::Saved(saved) => &saved.sections,
            _ => &[],
        }
    }
}

/// 화면을 그리고 누른 것을 돌려준다.
pub fn hub_save(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: &HubSaveView<'_>,
    form: &mut HubSaveForm,
) -> Option<HubSavePress> {
    let slot = view.slot;
    let saving = match view.step {
        HubSaveStep::Saving(wait) => Some(wait),
        _ => None,
    };
    let long = |name: &str| name.chars().count() > NAME_MAX;
    let refused = if form.selected.is_empty() {
        Some(copy.get("settings.share.none_selected"))
    } else {
        long(&form.name).then(String::new)
    };
    let screen = Screen {
        page: SharePage::Hub,
        id: "settings_hub_save",
        session: view.session,
        title: copy.fill("settings.hub.save_screen", &[&slot.n.to_string()]),
        action: Some(ScreenAction {
            label: copy.get("settings.hub.save_action"),
            busy: saving.is_some(),
            working: saving
                .filter(|wait| wait.shown)
                .map(|_| copy.get("settings.hub.saving")),
            refused,
        }),
        working: None,
        focus: match view.step {
            HubSaveStep::Choose => ScreenFocus::Back,
            HubSaveStep::Covered | HubSaveStep::Saving(_) => ScreenFocus::Keep,
            HubSaveStep::Told => match view.notice {
                // Enter를 한 번 더 눌러 아직 읽지 않은 내용에 저장하지 않게 한다.
                Some(
                    HubSaveNotice::Conflict(_) | HubSaveNotice::Emptied | HubSaveNotice::LeftOut(_),
                ) => ScreenFocus::BackAlways,
                _ => ScreenFocus::Action,
            },
            HubSaveStep::Canceled => ScreenFocus::Action,
        },
        to_top: view.step == HubSaveStep::Told,
    };
    let mut refresh = false;
    let pressed = screen.show(ui, theme, copy, |ui| {
        let mode = slot.state.save_mode(form.mode);
        // 저장을 누르면 앞의 알림은 사라진다.
        if let Some(notice) = view.notice.filter(|_| saving.is_none()) {
            refresh = notice.show(ui, theme, copy, view, form);
        }
        if !view.encrypted {
            let words = copy.get("settings.hub.plain_warn");
            status_line(ui, theme, ShareTone::Warning, &words);
        }
        if slot.state != HubSlotState::Empty {
            in_slot(ui, theme, copy, slot);
            block(ui, theme.spacing_xs, |ui| {
                head(ui, theme, &copy.get("settings.hub.mode"), None);
                let only = slot.state.only_new();
                let can_move = saving.is_none() && only.is_none();
                if let Some(chosen) = mode_choice(ui, theme, copy, mode, only.is_some(), can_move) {
                    form.mode = chosen;
                }
                if let Some(why) = only {
                    let secondary = theme.text_secondary().to_egui();
                    text(ui, theme, &copy.get(why), Face::Caption, secondary);
                }
            });
        }
        if matches!(slot.state, HubSlotState::Saved(_)) && !form.selected.is_empty() {
            let mode = slot.state.save_mode(form.mode);
            result_lines(
                ui,
                theme,
                copy,
                outcome(slot.state.sections(), &form.selected, mode),
            );
        }
        block(ui, theme.spacing_xs, |ui| {
            let title = copy.get("settings.hub.slot_name");
            head(ui, theme, &title, None);
            let input = Input::new()
                .id(ui.scope_id().with("settings_hub_slot_name"))
                .placeholder(&copy.get("settings.hub.slot_name_hint"))
                .invalid(long(&form.name))
                .enabled(saving.is_none())
                .width(ui.available_width().min(theme.field_width_xl.value()))
                .show(ui, theme, &mut form.name);
            input.widget_info(|| {
                let enabled = saving.is_none() && ui.is_enabled();
                let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, enabled, &title);
                info.current_text_value = Some(form.name.clone());
                info
            });
            if long(&form.name) {
                let words = copy.get("settings.hub.name_too_long");
                status_line(ui, theme, ShareTone::Danger, &words);
            }
        });
        picker(ui, theme, copy, &mut form.selected, saving.is_none());
    });
    if saving.is_some() {
        return None;
    }
    if refresh {
        Some(HubSavePress::Refresh)
    } else if pressed.back {
        Some(HubSavePress::Back)
    } else {
        pressed.action.then_some(HubSavePress::Save)
    }
}

impl HubSaveNotice {
    /// "새로고침"을 눌렀으면 참이다.
    fn show(
        &self,
        ui: &mut egui::Ui,
        theme: &Theme,
        copy: ShareCopy<'_>,
        view: &HubSaveView<'_>,
        form: &HubSaveForm,
    ) -> bool {
        let slot = view.slot;
        let numbered = |key| copy.fill(key, &[&slot.n.to_string()]);
        let mut detail = None;
        let (tone, title, body) = match self {
            Self::Unsure(reason) => (
                ShareTone::Danger,
                copy.get("settings.hub.save_failed"),
                vec![match reason {
                    Some(reason) => {
                        copy.fill("settings.hub.save_failed_desc", &[&reason.words(copy)])
                    }
                    None => saved_body(copy, false, Some(&slot.state)),
                }],
            ),
            Self::NotSaved(HubNotSaved::Check) => (
                ShareTone::Danger,
                numbered("settings.hub.not_saved"),
                vec![saved_body(copy, false, Some(&slot.state))],
            ),
            Self::NotSaved(cause) => {
                let words;
                (words, detail) = cause.words(copy);
                (
                    ShareTone::Danger,
                    numbered("settings.hub.not_saved"),
                    vec![words],
                )
            }
            Self::LeftOut(ids) => (
                ShareTone::Warning,
                copy.get("settings.share.list_updated"),
                vec![copy.fill("settings.hub.left_out_check", &[&copy.sections(ids)])],
            ),
            Self::TooLarge(size) => {
                let mut words = copy.fill("settings.hub.too_large_desc", &[size]);
                let keeps = slot.state.save_mode(form.mode) == HubSaveMode::Overwrite
                    && slot
                        .state
                        .sections()
                        .iter()
                        .any(|id| !form.selected.contains(id));
                if keeps {
                    words = sentences(copy, &words, &copy.get("settings.hub.too_large_kept"));
                }
                (
                    ShareTone::Danger,
                    copy.get("settings.hub.too_large"),
                    vec![words],
                )
            }
            Self::Conflict(diff) => {
                let mut body = vec![copy.get(match slot.state.only_new() {
                    Some(_) => "settings.hub.conflict_hidden",
                    None => "settings.hub.conflict_desc",
                })];
                let lines = [
                    ("settings.hub.conflict_added", &diff.added),
                    ("settings.hub.conflict_changed", &diff.changed),
                    ("settings.hub.conflict_removed", &diff.removed),
                ];
                body.extend(
                    lines
                        .iter()
                        .filter(|(_, ids)| !ids.is_empty())
                        .map(|(key, ids)| copy.fill(key, &[&copy.sections(ids)])),
                );
                (ShareTone::Warning, numbered("settings.hub.conflict"), body)
            }
            Self::Emptied => (
                ShareTone::Warning,
                numbered("settings.hub.emptied"),
                vec![copy.get("settings.hub.emptied_desc")],
            ),
        };
        let refresh = copy.get("settings.hub.refresh");
        let buttons: &[&str] = match self {
            Self::Unsure(_) => &[&refresh],
            _ => &[],
        };
        Notice {
            page: SharePage::Hub,
            tone,
            title: &title,
            path: None,
            body: &body,
            detail,
            buttons,
            focus: None,
            refused: None,
            reveal: false,
        }
        .show(ui, theme)
        .pressed
        .is_some()
    }
}

fn in_slot(ui: &mut egui::Ui, theme: &Theme, copy: ShareCopy<'_>, slot: &HubSlot) {
    block(ui, theme.spacing_xs, |ui| {
        head(ui, theme, &copy.get("settings.hub.in_slot"), None);
        if let HubSlotState::Saved(saved) = &slot.state
            && let Some(name) = &saved.name
        {
            let primary = theme.text_primary().to_egui();
            text(ui, theme, name, Face::Body, primary);
        }
        if let Some(line) = slot.saved_line(copy) {
            text(
                ui,
                theme,
                &line,
                Face::Caption,
                theme.text_muted().to_egui(),
            );
        }
        let sections = slot.state.sections();
        if !sections.is_empty() {
            let secondary = theme.text_secondary().to_egui();
            text(
                ui,
                theme,
                &copy.sections(sections),
                Face::Caption,
                secondary,
            );
        }
    });
}

fn result_lines(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    lines: [(&'static str, Vec<String>); 4],
) {
    let lines: Vec<(&str, String, String)> = lines
        .into_iter()
        .filter(|(_, ids)| !ids.is_empty())
        .map(|(key, ids)| (key, copy.get(key), copy.sections(&ids)))
        .collect();
    let label_width = lines
        .iter()
        .map(|(_, label, _)| Face::Caption.width(ui, theme, label))
        .fold(0.0, f32::max)
        .ceil();
    block(ui, theme.spacing_xs, |ui| {
        head(ui, theme, &copy.get("settings.hub.result"), None);
        for (key, label, names) in &lines {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let ink = match *key {
                    REMOVED => theme.accent_warning_raised(),
                    _ => theme.text_muted(),
                };
                let left = ui.cursor().left();
                text(ui, theme, label, Face::Caption, ink.to_egui());
                let start = left + label_width + theme.spacing_md.value();
                ui.add_space(start - ui.cursor().left());
                let secondary = theme.text_secondary().to_egui();
                text(ui, theme, names, Face::Caption, secondary);
            });
        }
    });
}

/// 한쪽이 늘 골라져 있는 카드 둘. 화살표 키로도 옮기고, 이번에 고른 것을 돌려준다. `only_new`면 덮어쓰기를 고를 수 없다.
fn mode_choice(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    mode: HubSaveMode,
    only_new: bool,
    can_move: bool,
) -> Option<HubSaveMode> {
    let base = ui.scope_id().with("settings_hub_save_mode");
    let id = |mode: HubSaveMode| base.with(mode == HubSaveMode::New);
    let other = match mode {
        HubSaveMode::Overwrite => HubSaveMode::New,
        HubSaveMode::New => HubSaveMode::Overwrite,
    };
    let mut picked = None;
    if can_move && ui.memory(|m| m.has_focus(id(mode))) {
        // 방향키가 egui의 포커스 이동으로 새지 않게 한다.
        let filter = egui::EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(id(mode), filter));
        let arrows = [
            egui::Key::ArrowLeft,
            egui::Key::ArrowRight,
            egui::Key::ArrowUp,
            egui::Key::ArrowDown,
        ];
        if ui.input(|i| arrows.iter().any(|key| i.key_pressed(*key))) {
            picked = Some(other);
            ui.memory_mut(|m| m.request_focus(id(other)));
        }
    }
    let chosen = picked.unwrap_or(mode);
    let gap = theme.spacing_sm.value();
    let width = ((ui.available_width() - gap) * 0.5).floor();
    let cards = [HubSaveMode::Overwrite, HubSaveMode::New].map(|mode| ModeCard {
        name: copy.get(match mode {
            HubSaveMode::Overwrite => "settings.hub.mode_overwrite",
            HubSaveMode::New => "settings.hub.mode_new",
        }),
        desc: copy.get(match mode {
            HubSaveMode::Overwrite => "settings.hub.mode_overwrite_desc",
            HubSaveMode::New => "settings.hub.mode_new_desc",
        }),
        on: mode == chosen,
        off: only_new && mode == HubSaveMode::Overwrite,
        mode,
    });
    let height = cards
        .iter()
        .map(|card| card.height(ui, theme, width))
        .fold(0.0, f32::max);
    let size = vec2(ui.available_width(), height);
    let (row, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    for (at, card) in cards.iter().enumerate() {
        let left = row.left() + (width + gap) * at as f32;
        let rect = Rect::from_min_size(egui::pos2(left, row.top()), vec2(width, height));
        if card.show(ui, theme, rect, id(card.mode)) && can_move && !card.on {
            picked = Some(card.mode);
        }
    }
    picked
}

struct ModeCard {
    mode: HubSaveMode,
    name: String,
    desc: String,
    on: bool,
    /// 고를 수 없다.
    off: bool,
}

impl ModeCard {
    fn pads(theme: &Theme) -> egui::Vec2 {
        let border = theme.border_width.value();
        vec2(
            theme.spacing_md.value() + border,
            theme.spacing_sm.value() + border,
        )
    }

    /// 고른 표시가 차지하는 폭.
    fn check(&self, theme: &Theme) -> f32 {
        match self.on {
            true => theme.icon_glyph_size_sm.value() + theme.spacing_xs.value(),
            false => 0.0,
        }
    }

    fn height(&self, ui: &egui::Ui, theme: &Theme, width: f32) -> f32 {
        let pads = Self::pads(theme);
        let inner = width - pads.x * 2.0;
        pads.y * 2.0
            + Face::Body.height(ui, theme, &self.name, inner - self.check(theme))
            + theme.label_detail_gap.value()
            + Face::Caption.height(ui, theme, &self.desc, inner)
    }

    fn show(&self, ui: &mut egui::Ui, theme: &Theme, rect: Rect, id: egui::Id) -> bool {
        // Tab은 고른 카드에만 멈춘다. 다른 카드로는 방향키로 간다.
        let sense = match (self.off, self.on) {
            (true, _) => egui::Sense::hover(),
            (false, true) => egui::Sense::click(),
            (false, false) => egui::Sense::CLICK,
        };
        let response = ui.interact(rect, id, sense);
        response.widget_info(|| {
            let enabled = !self.off && ui.is_enabled();
            egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, self.on, &self.name)
        });
        let edge = match self.on {
            true => theme.accent_primary(),
            false => theme.border_control(),
        };
        let radius = theme.corner_radius.value();
        ui.painter().rect_stroke(
            rect,
            radius,
            egui::Stroke::new(theme.border_width.value(), edge.to_egui()),
            egui::StrokeKind::Inside,
        );
        if shows_focus(ui, &response, !self.off) {
            paint_control_ring(
                ui.painter(),
                theme,
                rect,
                radius,
                control_ring_gap(theme),
                control_ring_color(theme, Ground::Panel),
            );
        }
        let inner = UiBuilder::new()
            .id_salt(id)
            .max_rect(rect.shrink2(Self::pads(theme)))
            .layout(Layout::top_down(Align::Min));
        let mut child = ui.new_child(inner);
        self.words(&mut child, theme);
        response.clicked()
    }

    fn words(&self, ui: &mut egui::Ui, theme: &Theme) {
        let (name, desc) = match self.off {
            true => (theme.text_disabled(), theme.text_disabled()),
            false => (theme.text_primary(), theme.text_secondary()),
        };
        ui.spacing_mut().item_spacing.y = theme.label_detail_gap.value();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_xs.value();
            if self.on {
                let side = theme.icon_glyph_size_sm.value();
                let line = vec2(side, Face::Body.line(theme));
                let (rect, _) = ui.allocate_exact_size(line, egui::Sense::hover());
                let rect = Rect::from_center_size(rect.center(), vec2(side, side));
                tasty_icons::CHECK
                    .image(side, name.to_egui())
                    .paint_at(ui, rect);
            }
            text(ui, theme, &self.name, Face::Body, name.to_egui());
        });
        text(ui, theme, &self.desc, Face::Caption, desc.to_egui());
    }
}
