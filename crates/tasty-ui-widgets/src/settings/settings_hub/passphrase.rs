//! 공유 암호를 넣거나 정하는 팝업의 내용. 글자는 [`HubPassphraseForm`]이 들고, 언제 지울지는 호출자가 정한다.

use tasty_type_appearance::theme::Theme;

use super::parts::{block, status_line};
use super::popups::{FooterLeft, HubPopupPress, Shell, note, op_failed};
use super::results::HubReason;
use crate::settings::settings_share::parts::{Face, remember_keyboard, text};
use crate::{
    Button, ButtonVariant, ControlSize, SecretField, SecretInput, ShareCopy, SharePage, ShareTone,
    ShareWait,
};

/// 새 암호의 가장 짧은 길이. 글자 수로 센다.
const SHORTEST: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubPassphraseKind {
    /// 이 컴퓨터에서 칸을 연다.
    Enter,
    TurnOn,
    Change,
    NewKey,
    TurnOff,
    /// 맞는 복구 키를 넣은 뒤 새 암호를 정한다. 왼쪽 버튼은 복구 키로 돌아간다.
    Recover,
}

/// 누른 일이 어디까지 왔는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubPassphraseStep<'a> {
    Ask,
    /// 칸과 버튼이 모두 비활성이다.
    Working(ShareWait),
    /// 암호로 열리지 않는다. 암호를 다시 적으면 말이 사라진다.
    Wrong,
    /// 확실히 바뀌지 않았다. 까닭을 모르면 비어 있다. `cleared`면 손상된 칸은 이미 비웠다.
    Failed {
        reason: Option<HubReason>,
        cleared: bool,
    },
    /// 이 번호의 칸들이 더 새 형식이라 바꿀 수 없다.
    Newer {
        slots: &'a [u8],
        cleared: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubPassphraseView<'a> {
    pub kind: HubPassphraseKind,
    pub step: HubPassphraseStep<'a>,
    /// 저장 칸의 키가 바뀌어 다시 묻는다.
    pub changed: bool,
    /// 이전 상태인 칸이 있어 새 암호를 정하는 길로 갈 수 없다.
    pub older: bool,
    /// 연 키를 이 컴퓨터가 기억할 수 있다. 로그인이나 키를 저장하지 못했으면 다시 묻지 않는다고 하지 않는다.
    pub remembers: bool,
}

/// 암호 칸에 적은 글. 버리면 지워진다.
#[derive(Debug)]
pub struct HubPassphraseForm {
    current: SecretField,
    first: SecretField,
    second: SecretField,
    /// 새 암호의 칸을 떠났거나 버튼을 눌러, 틀린 점을 보인다.
    checked: [bool; 2],
    /// 틀렸다는 말을 들은 뒤 암호를 다시 적었다.
    retyped: bool,
}

impl Default for HubPassphraseForm {
    fn default() -> Self {
        Self::with_id(egui::Id::unique("settings_hub_passphrase"))
    }
}

impl HubPassphraseForm {
    /// 한 화면에 팝업을 여럿 그리는 표본은 칸의 id를 서로 다르게 준다.
    pub fn with_id(id: egui::Id) -> Self {
        let field = |name| SecretField::new(id.with(name));
        Self {
            current: field("current"),
            first: field("first"),
            second: field("second"),
            checked: [false; 2],
            retyped: false,
        }
    }

    pub fn current(&self) -> &str {
        self.current.as_str()
    }

    /// 새 암호와, 다시 적은 새 암호.
    pub fn new_passphrase(&self) -> (&str, &str) {
        (self.first.as_str(), self.second.as_str())
    }

    /// 표본과 시험이 칸을 채운다. `checked`면 틀린 점을 바로 보인다.
    pub fn fill(&mut self, current: &str, first: &str, second: &str, checked: bool) {
        self.current.fill(current);
        self.first.fill(first);
        self.second.fill(second);
        self.checked = [checked; 2];
    }

    /// 같은 일을 다시 누를 때까지 틀렸다는 말을 보인다.
    fn asked_again(&mut self) {
        self.retyped = false;
    }

    fn is_short(&self) -> bool {
        self.first.as_str().chars().count() < SHORTEST
    }

    fn differs(&self) -> bool {
        self.first.as_str() != self.second.as_str()
    }

    fn is_filled(&self, kind: HubPassphraseKind) -> bool {
        let empty = |field: &SecretField| field.as_str().is_empty();
        !(kind.asks_current() && empty(&self.current)
            || kind.asks_new() && (empty(&self.first) || empty(&self.second)))
    }

    /// 처음으로 빈 칸. 모두 찼으면 첫 칸이다.
    fn first_empty(&self, kind: HubPassphraseKind) -> egui::Id {
        let current = kind.asks_current().then_some(&self.current);
        let new = kind.asks_new().then_some([&self.first, &self.second]);
        let fields: Vec<_> = current
            .into_iter()
            .chain(new.into_iter().flatten())
            .collect();
        let empty = fields.iter().find(|field| field.as_str().is_empty());
        empty.unwrap_or(&fields[0]).id()
    }
}

impl HubPassphraseKind {
    fn asks_current(self) -> bool {
        !matches!(self, Self::TurnOn | Self::Recover)
    }

    fn asks_new(self) -> bool {
        matches!(self, Self::TurnOn | Self::Change | Self::Recover)
    }

    fn words(self) -> Words {
        let base = Words {
            title: "settings.hub.enter_title",
            desc: None,
            confirm: "settings.hub.enter_confirm",
            working: "settings.hub.checking",
            failed: None,
        };
        match self {
            Self::Enter => base,
            Self::TurnOn => Words {
                title: "settings.hub.on_title",
                desc: Some("settings.hub.on_desc"),
                confirm: "settings.hub.on_confirm",
                working: "settings.hub.encrypting",
                failed: Some("settings.hub.on_failed"),
            },
            Self::Change => Words {
                title: "settings.hub.change_title",
                desc: Some("settings.hub.change_desc"),
                confirm: "settings.hub.change_confirm",
                working: "settings.hub.encrypting",
                failed: Some("settings.hub.change_failed"),
            },
            Self::NewKey => Words {
                title: "settings.hub.new_key_title",
                desc: Some("settings.hub.new_key_desc"),
                confirm: "settings.hub.new_key_confirm",
                working: "settings.hub.new_key_working",
                failed: Some("settings.hub.new_key_failed"),
            },
            Self::TurnOff => Words {
                title: "settings.hub.off_title",
                desc: Some("settings.hub.off_body"),
                confirm: "settings.hub.off_confirm",
                working: "settings.hub.off_working",
                failed: Some("settings.hub.off_failed"),
            },
            Self::Recover => Words {
                title: "settings.hub.recover_new_title",
                desc: Some("settings.hub.recover_new_desc"),
                confirm: "settings.hub.change_confirm",
                working: "settings.hub.encrypting",
                failed: Some("settings.hub.change_failed"),
            },
        }
    }
}

/// 종류마다 다른 문구의 키.
struct Words {
    title: &'static str,
    desc: Option<&'static str>,
    confirm: &'static str,
    working: &'static str,
    /// 실패 알림의 제목. 암호 입력에는 까닭만 있다.
    failed: Option<&'static str>,
}

/// 폭이 `width`일 때 스크롤하지 않고 모두 보이는 높이. 적은 글과 보이는 오류에 따라 달라지므로 그릴 때마다 잰다.
pub fn hub_passphrase_height(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubPassphraseView<'_>,
    form: &mut HubPassphraseForm,
    width: f32,
) -> f32 {
    super::popups::probe(ui, width, |ui| {
        Popup {
            theme,
            copy,
            view,
            probe: true,
        }
        .show(ui, form, false);
    })
}

/// 팝업의 내용을 그리고 누른 것을 돌려준다. `focus`면 처음으로 빈 칸이 포커스를 받는다. 새 암호가 짧거나 다르면 확인을 돌려주지
/// 않고 그 까닭을 보인다.
pub fn hub_passphrase(
    ui: &mut egui::Ui,
    theme: &Theme,
    copy: ShareCopy<'_>,
    view: HubPassphraseView<'_>,
    form: &mut HubPassphraseForm,
    focus: bool,
) -> Option<HubPopupPress> {
    Popup {
        theme,
        copy,
        view,
        probe: false,
    }
    .show(ui, form, focus)
}

struct Popup<'a> {
    theme: &'a Theme,
    copy: ShareCopy<'a>,
    view: HubPassphraseView<'a>,
    /// 높이만 잰다. 입력칸은 같은 크기의 빈자리로 둔다.
    probe: bool,
}

/// 칸 하나의 문구. `error`가 있으면 `hint` 대신 보인다.
struct FieldWords<'a> {
    label: &'a str,
    hint: Option<&'a str>,
    error: Option<&'a str>,
}

impl Popup<'_> {
    fn is_working(&self) -> bool {
        matches!(self.view.step, HubPassphraseStep::Working(_))
    }

    fn show(
        &self,
        ui: &mut egui::Ui,
        form: &mut HubPassphraseForm,
        focus: bool,
    ) -> Option<HubPopupPress> {
        let (theme, copy, kind) = (self.theme, self.copy, self.view.kind);
        let words = kind.words();
        let title = copy.get(words.title);
        let mut entered = None;
        let shell = Shell {
            theme,
            title: &title,
            tone: (kind == HubPassphraseKind::TurnOff).then_some(ShareTone::Warning),
            offset: focus.then_some(0.0),
            scrolls: !self.probe,
        };
        // 버튼은 칸을 그린 뒤의 글로 정한다. 내용을 먼저 그리므로 칸의 상태를 나누어 빌리지 않는다.
        let state = std::cell::RefCell::new(form);
        let pressed = shell.show(
            ui,
            |ui| entered = self.content(ui, &mut state.borrow_mut()),
            |ui, _| {
                let ready = state.borrow().is_filled(kind) && !self.is_working();
                self.footer(ui, &words, ready)
            },
        );
        let form = state.into_inner();
        if self.probe {
            return None;
        }
        if focus && !self.is_working() {
            let first = form.first_empty(kind);
            ui.memory_mut(|memory| memory.request_focus(first));
        }
        // 버튼에 포커스가 없을 때의 Enter는 켜져 있는 주 버튼이다.
        let entered = entered.or_else(|| {
            let none = ui.memory(|memory| memory.focused().is_none());
            let enter = none && ui.input(|input| input.key_pressed(egui::Key::Enter));
            enter.then(|| form.first_empty(kind))
        });
        let ready = form.is_filled(kind) && !self.is_working();
        let press = pressed.or_else(|| entered.filter(|_| ready).map(|_| HubPopupPress::Confirm));
        if let Some(field) = entered {
            // egui는 Enter에서 포커스를 놓는다. 보내지 않으면 적던 칸에 남는다.
            ui.memory_mut(|memory| memory.request_focus(field));
        }
        if press != Some(HubPopupPress::Confirm) {
            return press;
        }
        form.checked = [true; 2];
        if kind.asks_new() && (form.is_short() || form.differs()) {
            ui.ctx().request_repaint();
            return None;
        }
        form.asked_again();
        if entered.is_some() {
            remember_keyboard(ui.ctx(), SharePage::Hub, true);
        }
        press
    }

    /// Enter를 누른 칸을 돌려준다.
    fn content(&self, ui: &mut egui::Ui, form: &mut HubPassphraseForm) -> Option<egui::Id> {
        let (theme, copy, kind) = (self.theme, self.copy, self.view.kind);
        if let Some(desc) = kind.words().desc {
            let secondary = theme.text_secondary().to_egui();
            text(ui, theme, &copy.get(desc), Face::Body, secondary);
        }
        self.failure(ui);
        let mut entered = None;
        if kind.asks_current() {
            entered = self.current(ui, form);
        }
        if kind.asks_new() {
            let first = self.new_passphrase(ui, form);
            entered = entered.or(first);
            let risk = copy.get("settings.hub.no_recovery");
            note(ui, theme, ShareTone::Warning, "", risk, None);
        }
        if kind == HubPassphraseKind::Enter && self.view.older {
            let words = copy.get("settings.hub.pw_needs_slots");
            status_line(ui, theme, ShareTone::Info, &words);
        }
        entered
    }

    /// 칸 위의 알림.
    fn failure(&self, ui: &mut egui::Ui) {
        let (theme, copy) = (self.theme, self.copy);
        if self.view.changed {
            let words = copy.get("settings.hub.enter_changed");
            note(ui, theme, ShareTone::Info, "", words, None);
        }
        let title = self.view.kind.words().failed;
        let body = match (self.view.step, title) {
            (
                HubPassphraseStep::Ask | HubPassphraseStep::Working(_) | HubPassphraseStep::Wrong,
                _,
            ) => return,
            (HubPassphraseStep::Failed { reason, .. }, None) => {
                reason.map(|reason| reason.words(copy)).unwrap_or_default()
            }
            (HubPassphraseStep::Failed { reason, cleared }, Some(_)) => {
                op_failed(copy, reason, cleared)
            }
            (HubPassphraseStep::Newer { slots, cleared }, _) => {
                let names = slots.iter();
                let names: Vec<_> = names
                    .map(|n| copy.fill("settings.hub.slot", &[&n.to_string()]))
                    .collect();
                let key = if cleared {
                    "settings.hub.op_newer_cleared"
                } else {
                    "settings.hub.op_newer_desc"
                };
                copy.fill(key, &[&copy.list(&names)])
            }
        };
        let title = title.map(|key| copy.get(key)).unwrap_or_default();
        note(ui, theme, ShareTone::Danger, &title, body, None);
    }

    fn current(&self, ui: &mut egui::Ui, form: &mut HubPassphraseForm) -> Option<egui::Id> {
        let copy = self.copy;
        let enters = self.view.kind == HubPassphraseKind::Enter;
        let label = copy.get(if enters {
            "settings.hub.password"
        } else {
            "settings.hub.pw_current"
        });
        let hint = (enters && self.view.remembers).then(|| copy.get("settings.hub.enter_desc"));
        let wrong = self.view.step == HubPassphraseStep::Wrong && !form.retyped;
        let error = wrong.then(|| copy.get("settings.hub.pw_wrong"));
        let words = FieldWords {
            label: &label,
            hint: hint.as_deref(),
            error: error.as_deref(),
        };
        let response = self.field(ui, &mut form.current, &words)?;
        form.retyped |= response.changed();
        entered(ui, &response)
    }

    fn new_passphrase(&self, ui: &mut egui::Ui, form: &mut HubPassphraseForm) -> Option<egui::Id> {
        let copy = self.copy;
        let label = copy.get("settings.hub.pw_new");
        let hint = copy.get("settings.hub.pw_min");
        let shown = form.checked[0] && form.is_short() && !form.first.as_str().is_empty();
        let error = shown.then(|| copy.get("settings.hub.pw_short"));
        let words = FieldWords {
            label: &label,
            hint: Some(&hint),
            error: error.as_deref(),
        };
        let first = self.field(ui, &mut form.first, &words);
        form.checked[0] |= first.as_ref().is_some_and(egui::Response::lost_focus);

        let label = copy.get("settings.hub.pw_repeat");
        let shown = form.checked[1] && form.differs() && !form.second.as_str().is_empty();
        let error = shown.then(|| copy.get("settings.hub.pw_mismatch"));
        let words = FieldWords {
            label: &label,
            hint: None,
            error: error.as_deref(),
        };
        let second = self.field(ui, &mut form.second, &words);
        form.checked[1] |= second.as_ref().is_some_and(egui::Response::lost_focus);
        let responses = [first, second];
        responses
            .iter()
            .flatten()
            .find_map(|response| entered(ui, response))
    }

    /// 라벨, 칸, 그 아래의 오류나 안내. 높이만 잴 때는 응답이 없다.
    fn field(
        &self,
        ui: &mut egui::Ui,
        field: &mut SecretField,
        words: &FieldWords<'_>,
    ) -> Option<egui::Response> {
        let (theme, copy) = (self.theme, self.copy);
        block(ui, theme.spacing_xs, |ui| {
            let secondary = theme.text_secondary().to_egui();
            text(ui, theme, words.label, Face::Caption, secondary);
            let response = if self.probe {
                let height = theme.input_height().value();
                let height = height.max(ControlSize::Md.height(theme));
                ui.allocate_space(egui::vec2(ui.available_width(), height));
                None
            } else {
                let show = copy.get("settings.hub.pw_show");
                let hide = copy.get("settings.hub.pw_hide");
                let enabled = !self.is_working();
                let response = SecretInput::new(&show, &hide)
                    .invalid(words.error.is_some())
                    .enabled(enabled)
                    .show(ui, theme, field);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::PasswordInput,
                        enabled,
                        words.label,
                    )
                });
                Some(response)
            };
            if let Some(error) = words.error {
                status_line(ui, theme, ShareTone::Danger, error);
            } else if let Some(hint) = words.hint {
                let muted = theme.text_muted().to_egui();
                text(ui, theme, hint, Face::Caption, muted);
            }
            response
        })
    }

    fn footer(&self, ui: &mut egui::Ui, words: &Words, ready: bool) -> super::popups::Footer {
        let (theme, copy, view) = (self.theme, self.copy, self.view);
        let working = copy.get(words.working);
        let forgot = copy.get("settings.hub.forgot");
        let back = copy.get("settings.share.back");
        let left = match view.step {
            HubPassphraseStep::Working(wait) => wait.shown.then_some(FooterLeft::Working(&working)),
            _ if view.kind == HubPassphraseKind::Recover => Some(FooterLeft::Button(
                HubPopupPress::Side,
                Button::new(&back).variant(ButtonVariant::Ghost),
            )),
            _ if view.kind.asks_current() => Some(FooterLeft::Button(
                HubPopupPress::Side,
                Button::new(&forgot)
                    .variant(ButtonVariant::Ghost)
                    .enabled(view.kind != HubPassphraseKind::Enter || !view.older),
            )),
            _ => None,
        };
        let cancel = copy.get("settings.share.cancel");
        let confirm = copy.get(words.confirm);
        let variant = match view.kind {
            HubPassphraseKind::TurnOff => ButtonVariant::Danger,
            _ => ButtonVariant::Primary,
        };
        let buttons = vec![
            (
                HubPopupPress::Cancel,
                Button::new(&cancel)
                    .variant(ButtonVariant::Ghost)
                    .enabled(!self.is_working()),
            ),
            (
                HubPopupPress::Confirm,
                Button::new(&confirm).variant(variant).enabled(ready),
            ),
        ];
        super::popups::footer(ui, theme, left, buttons)
    }
}

/// 이 칸에서 Enter를 눌렀으면 그 칸.
pub(super) fn entered(ui: &egui::Ui, response: &egui::Response) -> Option<egui::Id> {
    let enter = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    enter.then_some(response.id)
}
