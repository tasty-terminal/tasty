//! 저장 칸의 목록과, 목록 대신 놓이는 안내.

use std::fmt;

use egui::vec2;

use super::parts::{beside, block, head, status_line};
use super::results::{HubConflict, HubReason, HubResult};
use super::{HubAction, HubFocus, HubNotice, Page};
use crate::settings::hub_themes::hub_themes_rule as rule;
use crate::settings::settings_share::parts::{
    Face, Hidden, in_view, note_press, one_line, platform_name, text, working_in,
};
use crate::{
    Button, ButtonVariant, CenterState, ControlSize, ShareCopy, SharePage, ShareTone, ShareWait,
    TagVariant, hover_tooltip_above_end, tag,
};

/// 저장 칸의 자리에 보이는 것.
#[derive(Debug, Clone, Copy)]
pub enum HubSlots<'a> {
    Loading,
    Failed(HubReason),
    /// 암호가 켜져 있던 계정을 Hub가 꺼졌다고 한다.
    Refused,
    /// Hub의 자료가 이 컴퓨터가 본 것보다 옛것이다.
    Stale,
    /// 이 컴퓨터가 본 자료가 Hub에 없다.
    Missing,
    /// 계정의 키 정보가 더 새 형식이다.
    KeyNewer,
    /// 계정의 키 정보를 읽을 수 없다.
    KeyBad,
    List(HubSlotList<'a>),
}

#[derive(Debug, Clone, Copy)]
pub struct HubSlotList<'a> {
    pub slots: &'a [HubSlot],
    pub sharing: HubSharing,
    /// 비우는 칸들.
    pub clearing: &'a [(u8, ShareWait)],
    /// 저장하는 칸들. 그 행의 버튼은 바로 비활성이다.
    pub saving: &'a [(u8, ShareWait)],
    /// 받는 칸. 그 행의 버튼은 바로 비활성이다.
    pub getting: Option<(u8, ShareWait)>,
}

/// Hub 암호의 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubSharing {
    Off,
    On,
    /// 켜져 있고 이 컴퓨터에 키가 없다.
    Locked,
}

/// 저장 칸 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubSlot {
    pub n: u8,
    /// 이 컴퓨터의 시간대로 적은 저장 시각. 빈 칸과, 받은 옛 버전이 빈 칸이던 [`HubSlotState::Older`]에는 없다.
    pub at: String,
    pub state: HubSlotState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubSlotState {
    Empty,
    Saved(HubSlotSaved),
    /// 암호화되어 있고 이 컴퓨터에 키가 없다.
    Locked,
    /// 더 새 형식이다.
    Newer,
    Damaged,
    /// 이 컴퓨터가 본 것보다 옛 내용이라 읽지 않았다.
    Older,
}

/// 읽은 칸의 내용.
#[derive(Clone, PartialEq, Eq)]
pub struct HubSlotSaved {
    pub name: Option<String>,
    /// 저장된 플랫폼 이름.
    pub platform: String,
    pub device: Option<String>,
    pub sections: Vec<String>,
}

/// 이름은 뺀다.
impl fmt::Debug for HubSlotSaved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubSlotSaved")
            .field("name", &self.name.as_ref().map(|_| Hidden))
            .field("platform", &self.platform)
            .field("device", &self.device.as_ref().map(|_| Hidden))
            .field("sections", &self.sections)
            .finish()
    }
}

impl<'a> HubSlots<'a> {
    /// `n`번 칸의 행에 보이는 지금 내용. 목록이 없거나 비우거나 저장하는 중이거나 이전 상태면 없다.
    pub(super) fn shows(self, n: u8) -> Option<&'a HubSlotState> {
        match self {
            Self::List(list) if !list.is_changing(n) => {
                let state = &list.slots.iter().find(|slot| slot.n == n)?.state;
                (*state != HubSlotState::Older).then_some(state)
            }
            _ => None,
        }
    }

    /// `focus`가 가리키는, 저장 칸의 자리에서 지금 누를 수 있는 버튼.
    pub(super) fn button(self, focus: HubFocus) -> Option<HubFocus> {
        let own = match focus {
            HubFocus::Clear(n) | HubFocus::Save(n) | HubFocus::Get(n) | HubFocus::Row(n) => Some(n),
            HubFocus::Forget(own) => own,
            HubFocus::Again => {
                let blocked = !matches!(self, Self::Loading | Self::List(_));
                return blocked.then_some(focus);
            }
            _ => return None,
        };
        let Some(n) = own else {
            return matches!(self, Self::Stale | Self::Missing).then_some(focus);
        };
        let Self::List(list) = self else {
            return None;
        };
        let slot = list.slots.iter().find(|slot| slot.n == n)?;
        let mut buttons = list.buttons(slot).into_iter().map(|button| button.focus);
        match focus {
            HubFocus::Row(_) => buttons.next(),
            _ => buttons.find(|button| *button == focus),
        }
        .filter(|_| !list.is_busy(n))
    }
}

/// 행의 버튼 하나.
struct RowButton {
    key: &'static str,
    action: HubAction,
    variant: ButtonVariant,
    focus: HubFocus,
}

impl HubSlotList<'_> {
    /// 이 칸을 비우거나 저장하고 있어 행에 보이는 것이 곧 바뀐다.
    fn is_changing(&self, n: u8) -> bool {
        let mut waits = self.clearing.iter().chain(self.saving);
        waits.any(|(own, _)| *own == n)
    }

    /// 이 칸에서 하는 일이 끝나지 않아 버튼을 누를 수 없다.
    fn is_busy(&self, n: u8) -> bool {
        self.is_changing(n) || self.getting.is_some_and(|(own, _)| own == n)
    }

    /// 행에 놓일 버튼을 왼쪽부터.
    fn buttons(&self, slot: &HubSlot) -> Vec<RowButton> {
        let n = slot.n;
        let mut buttons = Vec::new();
        if self.can_save(slot) {
            buttons.push(RowButton {
                key: "settings.hub.save_here",
                action: HubAction::Save(n),
                variant: ButtonVariant::Secondary,
                focus: HubFocus::Save(n),
            });
        }
        if can_get(slot) {
            buttons.push(RowButton {
                key: "settings.hub.get",
                action: HubAction::Get(n),
                variant: ButtonVariant::Secondary,
                focus: HubFocus::Get(n),
            });
        }
        if can_clear(slot) {
            buttons.push(RowButton {
                key: "settings.hub.clear",
                action: HubAction::Clear(n),
                variant: ButtonVariant::Ghost,
                focus: HubFocus::Clear(n),
            });
        }
        if slot.state == HubSlotState::Older {
            buttons.push(RowButton {
                key: FORGET.0,
                action: HubAction::Forget(Some(n)),
                variant: ButtonVariant::Secondary,
                focus: HubFocus::Forget(Some(n)),
            });
        }
        buttons
    }

    /// 키가 없는 계정에는 저장할 수 없다.
    fn can_save(&self, slot: &HubSlot) -> bool {
        self.sharing != HubSharing::Locked
            && !matches!(slot.state, HubSlotState::Locked | HubSlotState::Older)
    }
}

impl HubSlot {
    /// 언제 어디서 저장했는지. 빈 칸에는 없다.
    pub(super) fn saved_line(&self, copy: ShareCopy<'_>) -> Option<String> {
        match &self.state {
            HubSlotState::Empty => None,
            HubSlotState::Saved(saved) => {
                let platform = platform_name(&saved.platform);
                let line = copy.fill("settings.hub.saved_from", &[&self.at, platform]);
                Some(match &saved.device {
                    Some(device) => format!("{line} \u{b7} {device}"),
                    None => line,
                })
            }
            _ => Some(copy.fill("settings.hub.saved_at", &[&self.at])),
        }
    }
}

/// 문장 둘을 잇는다. 일본어와 중국어는 문장 사이를 띄우지 않는다.
pub(super) fn sentences(copy: ShareCopy<'_>, first: &str, second: &str) -> String {
    let gap = match copy.lang {
        "ja" | "zh-Hans" => "",
        _ => " ",
    };
    format!("{first}{gap}{second}")
}

const TRY_AGAIN: (&str, HubAction) = ("settings.share.try_again", HubAction::Refresh);
const FORGET: (&str, HubAction) = ("settings.hub.forget", HubAction::Forget(None));

impl Page<'_, '_> {
    pub(super) fn slots(
        &mut self,
        ui: &mut egui::Ui,
        slots: HubSlots<'_>,
        conflict: Option<HubConflict>,
        results: &[HubResult],
    ) {
        let (theme, copy) = (self.theme, self.copy);
        block(ui, theme.spacing_sm, |ui| {
            let title = copy.get("settings.hub.slots");
            let label = copy.get("settings.hub.refresh");
            let refresh = Button::new(&label)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .enabled(!matches!(slots, HubSlots::Loading))
                .request_focus(self.focused(HubFocus::Refresh));
            if head(ui, theme, &title, Some(refresh)) {
                self.press(HubAction::Refresh);
            }
            let no_sync = copy.get("settings.hub.no_sync");
            let muted = theme.text_muted().to_egui();
            text(ui, theme, &no_sync, Face::Caption, muted);
            if let Some(conflict) = conflict {
                // 비우거나 저장하는 중인 칸이 있으면 그 칸의 최신 내용은 보이지 않는다.
                let listed = matches!(
                    slots,
                    HubSlots::List(list) if list.clearing.is_empty() && list.saving.is_empty()
                );
                self.conflict(ui, conflict, listed);
            }
            self.results(ui, results, Some(slots));
            self.slots_body(ui, slots);
        });
    }

    fn slots_body(&mut self, ui: &mut egui::Ui, slots: HubSlots<'_>) {
        let (danger, warning) = (HubNotice::DANGER, HubNotice::WARNING);
        let (base, title, body, buttons): (_, _, _, &[_]) = match slots {
            HubSlots::Loading => {
                let title = self.copy.get("settings.hub.loading");
                CenterState::loading(&title).show(ui, self.theme, None);
                return;
            }
            HubSlots::Failed(reason) => {
                return self.not_loaded(ui, reason);
            }
            HubSlots::List(list) => return self.list(ui, list),
            HubSlots::Refused => (
                danger,
                "settings.hub.refused_title",
                "settings.hub.refused_body",
                &[TRY_AGAIN],
            ),
            HubSlots::Stale => (
                warning,
                "settings.hub.stale_title",
                "settings.hub.stale_body",
                &[TRY_AGAIN, FORGET],
            ),
            HubSlots::Missing => (
                warning,
                "settings.hub.missing_title",
                "settings.hub.missing_body",
                &[TRY_AGAIN, FORGET],
            ),
            HubSlots::KeyNewer => (
                warning,
                "settings.hub.key_newer_title",
                "settings.hub.key_newer_body",
                &[TRY_AGAIN],
            ),
            HubSlots::KeyBad => (
                danger,
                "settings.hub.key_bad_title",
                "settings.hub.key_bad_body",
                &[TRY_AGAIN],
            ),
        };
        let notice = HubNotice {
            title,
            body: &self.copy.get(body),
            buttons,
            focus: match self.focus {
                Some(HubFocus::Again) => Some(HubAction::Refresh),
                Some(HubFocus::Forget(None)) => Some(HubAction::Forget(None)),
                _ => None,
            },
            ..base
        };
        self.notice(ui, notice);
    }

    fn list(&mut self, ui: &mut egui::Ui, list: HubSlotList<'_>) {
        let theme = self.theme;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            rule(ui, theme);
            for slot in list.slots {
                ui.push_id(("hub_slot", slot.n), |ui| {
                    ui.add_space(theme.spacing_md.value());
                    let own = |(n, _): &&(u8, ShareWait)| *n == slot.n;
                    match list.clearing.iter().find(own) {
                        Some((_, wait)) => self.clearing(ui, slot, *wait),
                        None => self.slot(ui, slot, list),
                    }
                    ui.add_space(theme.spacing_md.value());
                    rule(ui, theme);
                });
            }
        });
    }

    fn clearing(&mut self, ui: &mut egui::Ui, slot: &HubSlot, wait: ShareWait) {
        let theme = self.theme;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
            self.slot_number(ui, slot);
            if wait.shown {
                let word = self.copy.get("settings.hub.clearing");
                working_in(ui, theme, &word, Face::Body.line(theme));
            }
        });
    }

    fn slot_number(&self, ui: &mut egui::Ui, slot: &HubSlot) {
        let words = self.copy.fill("settings.hub.slot", &[&slot.n.to_string()]);
        let ink = self.theme.text_secondary().to_egui();
        text(ui, self.theme, &words, Face::Body, ink);
    }

    fn slot(&mut self, ui: &mut egui::Ui, slot: &HubSlot, list: HubSlotList<'_>) {
        let (theme, copy) = (self.theme, self.copy);
        let own = |(n, wait): &(u8, ShareWait)| *n == slot.n && wait.shown;
        let busy = if list.saving.iter().any(own) {
            Some("settings.hub.saving")
        } else {
            let getting = list.getting.as_ref().is_some_and(own);
            getting.then_some("settings.hub.getting")
        };
        block(ui, theme.spacing_xs, |ui| {
            let line = match slot.state {
                HubSlotState::Older => None,
                _ => slot.saved_line(copy),
            };
            let caption = Face::Caption.line(theme);
            let gap = theme.label_detail_gap.value();
            let second = line.is_some() || busy.is_some();
            let height = Face::Body.line(theme) + if second { gap + caption } else { 0.0 };

            let buttons = list.buttons(slot);
            let labels: Vec<String> = buttons.iter().map(|button| copy.get(button.key)).collect();
            let button = |at: usize| {
                Button::new(&labels[at])
                    .variant(buttons[at].variant)
                    .size(ControlSize::Sm)
                    .request_focus(self.focused(buttons[at].focus))
                    .enabled(!list.is_busy(slot.n))
            };
            let widths: f32 = (0..buttons.len())
                .map(|at| button(at).desired_width(ui, theme).value())
                .sum();
            let gaps = theme.spacing_xs.value() * buttons.len().saturating_sub(1) as f32;
            let mut seen = false;
            let left = |ui: &mut egui::Ui| {
                ui.spacing_mut().item_spacing.y = gap;
                seen = self.slot_name(ui, slot);
                if let Some(key) = busy {
                    working_in(ui, theme, &copy.get(key), caption);
                } else if let Some(line) = &line {
                    let muted = theme.text_muted().to_egui();
                    let drawn = one_line(ui, theme, line, Face::Caption, muted);
                    hover_tooltip_above_end(ui, theme, &drawn, line);
                }
            };
            let pressed = beside(ui, theme, height, widths + gaps, left, |ui| {
                let mut pressed = None;
                for (at, RowButton { action, .. }) in buttons.iter().enumerate() {
                    let drawn = button(at).show(ui, theme);
                    note_press(ui, SharePage::Hub, &drawn);
                    if drawn.clicked() {
                        pressed = Some(action.clone());
                    }
                }
                pressed
            });
            if let Some(action) = pressed {
                self.press(action);
            }
            // 이전 상태이거나 잠긴 칸은 앞서 바꾼 것이 되었는지 알려 주지 못한다. 저장하는 칸의 내용은 곧 바뀐다.
            let tells = !matches!(slot.state, HubSlotState::Older | HubSlotState::Locked);
            if seen && tells && !list.is_changing(slot.n) {
                self.drawn.rows.push(slot.n);
            }
            self.slot_desc(ui, slot);
        });
    }

    /// 칸의 첫 줄. 잘리지 않고 그려졌으면 참이다.
    fn slot_name(&self, ui: &mut egui::Ui, slot: &HubSlot) -> bool {
        let (theme, copy) = (self.theme, self.copy);
        let muted = theme.text_muted().to_egui();
        let size = vec2(ui.available_width(), Face::Body.line(theme));
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let line = ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
            self.slot_number(ui, slot);
            match &slot.state {
                HubSlotState::Locked => {
                    let side = theme.icon_glyph_size_sm.value();
                    let (rect, _) = ui.allocate_exact_size(vec2(side, side), egui::Sense::hover());
                    tasty_icons::LOCK.image(side, muted).paint_at(ui, rect);
                }
                HubSlotState::Empty => {
                    let words = copy.get("settings.hub.empty");
                    text(ui, theme, &words, Face::Body, muted);
                }
                HubSlotState::Saved(HubSlotSaved {
                    name: Some(name), ..
                }) => {
                    let primary = theme.text_primary().to_egui();
                    let drawn = one_line(ui, theme, name, Face::Strong, primary);
                    hover_tooltip_above_end(ui, theme, &drawn, name);
                }
                HubSlotState::Saved(_) => {
                    let words = copy.get("settings.hub.untitled");
                    text(ui, theme, &words, Face::Absent, muted);
                }
                HubSlotState::Newer | HubSlotState::Damaged | HubSlotState::Older => {}
            }
        });
        in_view(ui, line.response.rect)
    }

    fn slot_desc(&self, ui: &mut egui::Ui, slot: &HubSlot) {
        let (theme, copy) = (self.theme, self.copy);
        let secondary = theme.text_secondary().to_egui();
        let warn = match &slot.state {
            HubSlotState::Empty => return,
            HubSlotState::Saved(saved) => {
                let names = copy.sections(&saved.sections);
                if !names.is_empty() {
                    text(ui, theme, &names, Face::Caption, secondary);
                }
                return;
            }
            HubSlotState::Locked => {
                let words = copy.get("settings.hub.locked_desc");
                text(ui, theme, &words, Face::Caption, secondary);
                return;
            }
            HubSlotState::Newer => copy.get("settings.hub.newer_desc"),
            HubSlotState::Damaged => copy.get("settings.hub.damaged_desc"),
            HubSlotState::Older => match slot.at.as_str() {
                // 받은 옛 버전이 빈 칸이면 저장 시각이 없다.
                "" => copy.get("settings.hub.slot_older_no_time"),
                at => copy.fill("settings.hub.slot_older", &[at]),
            },
        };
        status_line(ui, theme, ShareTone::Warning, &warn);
    }

    /// Hub 암호의 상태. 칸과 함께 오므로 목록이 보일 때만 둔다.
    pub(super) fn password(&mut self, ui: &mut egui::Ui, sharing: HubSharing) {
        let (theme, copy) = (self.theme, self.copy);
        let (variant, label, desc) = match sharing {
            HubSharing::Off => (
                TagVariant::Default,
                "settings.hub.pw_off",
                "settings.hub.pw_off_desc",
            ),
            HubSharing::On => (
                TagVariant::Success,
                "settings.hub.pw_on",
                "settings.hub.pw_on_desc",
            ),
            HubSharing::Locked => (
                TagVariant::Warning,
                "settings.hub.pw_locked",
                "settings.hub.pw_locked_desc",
            ),
        };
        block(ui, theme.spacing_sm, |ui| {
            head(ui, theme, &copy.get("settings.hub.password"), None);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = theme.spacing_sm.value();
                tag(ui, theme, &copy.get(label), variant, false);
                let secondary = theme.text_secondary().to_egui();
                text(ui, theme, &copy.get(desc), Face::Caption, secondary);
            });
        });
    }
}

fn can_get(slot: &HubSlot) -> bool {
    matches!(slot.state, HubSlotState::Saved(_))
}

fn can_clear(slot: &HubSlot) -> bool {
    !matches!(slot.state, HubSlotState::Empty | HubSlotState::Older)
}
