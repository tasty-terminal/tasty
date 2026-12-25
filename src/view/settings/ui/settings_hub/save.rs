//! 저장 칸에 저장하는 화면. 고른 것을 들고 있다가 저장을 맡기고, 저장이 끝난 말을 보인다.
//!
//! 저장은 화면이나 창이 닫혀도 `app::hub_account`가 끝까지 한다. 화면은 자기가 보인 목록을 함께 맡기고, 그 뒤에 바뀐 것은
//! App이 견주어 알려 준다.

use std::sync::atomic::{AtomicU64, Ordering};

use tasty_hub_account::Sharing;
use tasty_settings_share::doc::OverwriteWarning;
use tasty_type_appearance::theme::Theme;
use tasty_ui_widgets::{
    HubFocus, HubLoss, HubSaveForm, HubSaveMode, HubSaveNotice, HubSavePress, HubSaveStep,
    HubSaveView, HubSlot, HubSlotState, hub_save, share_section_rank, share_sections,
};

use super::super::SettingsUiState;
use super::super::settings_share::{ShareNext, Waiting, copy};
use super::question::Question;
use super::{HubState, page};
use crate::app::hub_account::{Listed, SaveAsk, SaveNews, SaveScreen};
use crate::i18n::t;

/// 창을 다시 열어도 앞 창의 저장 화면과 번호가 겹치지 않는다.
static SCREENS: AtomicU64 = AtomicU64::new(1);

pub(super) struct Save {
    pub(super) number: u64,
    /// 화면이 보이는 목록과 칸.
    listed: Listed,
    slot: HubSlot,
    pub(super) form: HubSaveForm,
    /// App이 준 번호와 함께 있다.
    notice: Option<(u64, HubSaveNotice)>,
    step: Step,
    /// 저장 칸의 키를 읽지 못했다. 화면을 뒤에 두고 페이지가 그 안내를 보인다.
    store: bool,
    /// 아직 묻지 않은 질문.
    question: Option<SaveQuestion>,
}

/// 보내기 전에 묻는 것.
pub(super) enum SaveQuestion {
    /// 다른 플랫폼에서 저장한 섹션을 덮는다.
    Loss(Vec<HubLoss>),
    /// 내용을 보일 수 없는 이 칸을 모두 바꾼다.
    Replace(HubSlot),
}

enum Step {
    Choose,
    /// 저장을 눌렀다. 저장하지 않은 편집을 어떻게 할지 묻고 있을 수 있다.
    Pressed,
    Saving(Waiting),
    /// 알림이 나왔고 아직 그리지 않았다.
    Told,
    /// 질문을 취소했고 아직 그리지 않았다.
    Canceled,
}

impl Save {
    fn new(listed: Listed, slot: HubSlot) -> Self {
        let name = match &slot.state {
            HubSlotState::Saved(saved) => saved.name.clone().unwrap_or_default(),
            _ => String::new(),
        };
        Self {
            number: SCREENS.fetch_add(1, Ordering::Relaxed),
            listed,
            slot,
            form: HubSaveForm {
                selected: share_sections().map(str::to_owned).collect(),
                mode: HubSaveMode::Overwrite,
                name,
            },
            notice: None,
            step: Step::Choose,
            store: false,
            question: None,
        }
    }

    /// 이번에 그릴 때. 알림과 포커스는 화면이 드러났을 때 한 번만 옮긴다.
    fn step(&mut self, ui: &egui::Ui, th: &Theme, covered: bool) -> HubSaveStep {
        if let Step::Saving(since) = &mut self.step {
            return HubSaveStep::Saving(since.shown_late(ui, th));
        }
        if covered {
            return HubSaveStep::Covered;
        }
        match std::mem::replace(&mut self.step, Step::Choose) {
            Step::Told => HubSaveStep::Told,
            // 묻던 것이 사라졌는데 저장을 시작하지 않았다.
            Step::Pressed | Step::Canceled => HubSaveStep::Canceled,
            Step::Choose | Step::Saving(_) => HubSaveStep::Choose,
        }
    }

    fn tell(&mut self, id: u64, notice: HubSaveNotice, listed: Listed) {
        if let HubSaveNotice::LeftOut(ids) = &notice {
            self.form.selected.retain(|own| !ids.contains(own));
        }
        let mut rows = page::rows(&listed.snapshot).into_iter();
        if let Some(slot) = rows.find(|slot| slot.n == self.slot.n) {
            self.slot = slot;
        }
        self.listed = listed;
        self.notice = Some((id, notice));
        self.step = Step::Told;
        self.store = false;
    }
}

impl HubState {
    pub(super) fn open_save(&mut self, n: u8) {
        if let Some((listed, slot)) = self.slot(n) {
            self.focus = None;
            // 받던 칸은 저장 화면을 나온 뒤에 열리지 않는다.
            self.drop_received();
            self.asks.leave_get |= self.state.getting.is_some();
            self.save = Some(Save::new(listed, slot));
        }
    }

    /// 저장 화면이 열려 있으면 그리고 참을 준다.
    pub(super) fn draw_save(&mut self, ui: &mut egui::Ui, th: &Theme, covered: bool) -> bool {
        if !self.covers_the_slots_to_save() {
            return false;
        }
        let Some(save) = &mut self.save else {
            return false;
        };
        let (number, n) = (save.number, save.slot.n);
        let question = save.question.take_if(|_| !covered);
        let step = save.step(ui, th, covered || question.is_some());
        let view = HubSaveView {
            slot: &save.slot,
            encrypted: save.listed.snapshot.sharing() == Some(Sharing::Encrypted),
            step,
            notice: save.notice.as_ref().map(|(_, notice)| notice),
            session: number,
        };
        let press = hub_save(ui, th, copy(), &view, &mut save.form);
        let saving = matches!(step, HubSaveStep::Saving(_));
        // 포커스가 없는 창이나 다른 것이 덮은 화면에 그려진 것은 본 것이 아니다.
        if !covered && !saving && ui.input(|input| input.focused) {
            self.asks.saw_save = save.notice.as_ref().map(|(id, _)| *id);
            if page::listed(&self.state) == Some(&save.listed) {
                self.asks.saw_rows.insert((save.listed.number, n));
            }
        }
        match press {
            Some(HubSavePress::Save) => {
                save.notice = None;
                save.step = Step::Pressed;
                self.press = Some(ShareNext::SaveSlot(SaveAsk {
                    screen: number,
                    listed: save.listed.clone(),
                    n,
                    form: save.form.clone(),
                }));
            }
            Some(HubSavePress::Back) => {
                self.asks.leave_save = Some(number);
                self.close_save();
            }
            Some(HubSavePress::Refresh) => {
                self.asks.leave_save = Some(number);
                self.asks.refresh = true;
                self.close_save();
                self.focus_on(HubFocus::Refresh);
            }
            None => {}
        }
        if press.is_some() {
            ui.ctx().request_repaint();
        }
        if let Some(question) = question {
            self.ask(Question::Save(number, n, question));
        }
        true
    }

    /// 저장 화면이 저장 칸의 목록을 덮고 있는지.
    pub(super) fn covers_the_slots_to_save(&self) -> bool {
        self.save.as_ref().is_some_and(|save| !save.store)
    }

    /// 저장 화면을 닫고 저장 칸으로 돌아간다.
    fn close_save(&mut self) {
        if let Some(save) = self.save.take() {
            let n = save.slot.n;
            self.focus_first(vec![
                HubFocus::Save(n),
                HubFocus::Row(n),
                HubFocus::Again,
                HubFocus::Refresh,
            ]);
        }
    }

    pub(super) fn save_screen(&self) -> SaveScreen {
        SaveScreen {
            page: self.opened && !self.left,
            screen: self.save.as_ref().map(|save| save.number),
        }
    }

    /// 저장하지 않은 편집이 정리됐다. 그사이 화면이 사라졌으면 저장하지 않는다.
    pub(in crate::view::settings::ui) fn proceed_save(&mut self, ask: SaveAsk) {
        if let Some(save) = self.save.as_mut().filter(|save| save.number == ask.screen) {
            save.step = Step::Saving(Waiting::default());
            self.asks.save = Some(ask);
        }
    }

    /// 이 번호의 저장 화면이 아직 있는지.
    pub(in crate::view::settings::ui) fn has_save_screen(&self, screen: u64) -> bool {
        self.save.as_ref().is_some_and(|save| save.number == screen)
    }

    /// 보내기 전의 질문에 답했다.
    pub(super) fn answer_save(&mut self, screen: u64, go_on: bool) {
        let Some(save) = self.save.as_mut().filter(|save| save.number == screen) else {
            return;
        };
        if go_on {
            save.step = Step::Saving(Waiting::default());
            self.asks.save_anyway = Some(screen);
        } else {
            save.step = Step::Canceled;
            self.asks.cancel_save = Some(screen);
        }
    }

    fn hear_save(&mut self, screen: u64, news: SaveNews) {
        let Some(save) = self.save.as_mut().filter(|save| save.number == screen) else {
            return;
        };
        match news {
            SaveNews::Told { id, notice, listed } => save.tell(id, notice, *listed),
            SaveNews::Loss(warnings) => {
                save.step = Step::Choose;
                save.question = Some(SaveQuestion::Loss(losses(&warnings)));
            }
            SaveNews::Replace => {
                save.step = Step::Choose;
                save.question = Some(SaveQuestion::Replace(save.slot.clone()));
            }
            SaveNews::KeyStore => {
                save.step = Step::Choose;
                save.store = true;
            }
            SaveNews::Idle => save.step = Step::Canceled,
            SaveNews::Close => self.close_save(),
        }
    }
}

impl SettingsUiState {
    pub(in crate::view::settings) fn hear_hub_save(&mut self, screen: u64, news: SaveNews) {
        self.hub.hear_save(screen, news);
    }
}

/// 질문의 행. 화면의 다른 목록과 같은 순서로 놓는다.
pub(super) fn losses(warnings: &[OverwriteWarning]) -> Vec<HubLoss> {
    let mut rows: Vec<HubLoss> = warnings.iter().map(loss).collect();
    rows.sort_by_key(|row| share_section_rank(&row.section).unwrap_or(usize::MAX));
    rows
}

/// 문서에서 온 경로는 아는 것만 이름으로 보인다. 수는 모두 세고, 이름을 모르는 값이 더 있으면 있다고 한다.
pub(super) fn loss(warning: &OverwriteWarning) -> HubLoss {
    let lost = warning.lost.as_deref();
    let mut kinds: Vec<String> = Vec::new();
    let mut more = false;
    for values in lost.into_iter().flatten() {
        more |= values.unlisted > 0;
        for path in &values.paths {
            match setting_name(path) {
                Some(name) if kinds.contains(&name) => {}
                Some(name) => kinds.push(name),
                None => more = true,
            }
        }
    }
    HubLoss {
        section: warning.section.name().to_owned(),
        platform: warning.written_by.as_str().to_owned(),
        count: lost.map(|lost| lost.iter().map(|values| values.count() as u64).sum()),
        kinds,
        more,
    }
}

/// 다른 플랫폼에만 있는 설정의 이름. 라벨에서 끝의 콜론을 뗀다.
fn setting_name(path: &str) -> Option<String> {
    let key = match path {
        "general.option_as_meta" => "settings.terminal.option_as_meta_label",
        "general.link_click_modifier" => "settings.terminal.link_modifier_label",
        "keybindings.mac.alt_key" => "settings.keybindings.alt_key_label",
        _ => return None,
    };
    Some(t(key).trim_end_matches([':', '：']).to_owned())
}
