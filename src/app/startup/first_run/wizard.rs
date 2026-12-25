//! 마법사 진행 상태와 설정 편집. 편집은 바뀐 필드만 들고 있다가 완료 때 설정 소유자의 최신값 위에
//! 덮어 한 번 저장한다. 취소는 설정 편집만 버리고, 단계에서 이미 일어난 외부 효과(CLI PATH 등록,
//! 플러그인 설치)는 되돌리지 않는다. 저장 결과는 소유자의 완료 신호로 비동기로 받는다.

use std::collections::BTreeMap;
#[cfg(unix)]
use std::path::PathBuf;

use tasty_settings::AppearanceSettings;

use crate::settings::{KeybindingSettings, PluginSettingValue, Settings};

/// 마법사 단계. 순서는 [`SetupStep::ORDER`]다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SetupStep {
    Language,
    Appearance,
    Keybindings,
    Shell,
    CliPath,
    Plugins,
    Done,
}

impl SetupStep {
    pub(crate) const ORDER: [Self; 7] = [
        Self::Language,
        Self::Appearance,
        Self::Keybindings,
        Self::Shell,
        Self::CliPath,
        Self::Plugins,
        Self::Done,
    ];

    pub(crate) fn index(self) -> usize {
        Self::ORDER
            .iter()
            .position(|step| *step == self)
            .unwrap_or_default()
    }

    fn following(self) -> Self {
        Self::ORDER
            .get(self.index() + 1)
            .copied()
            .unwrap_or(Self::Done)
    }

    fn preceding(self) -> Self {
        self.index()
            .checked_sub(1)
            .and_then(|i| Self::ORDER.get(i).copied())
            .unwrap_or(Self::Language)
    }
}

/// 마법사를 연 경로.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WizardOrigin {
    /// 설정 파일이 없는 부팅. 런타임 engine이 아직 없다.
    FirstRun,
    /// 메뉴·설정에서 다시 열었다. 실행 중인 런타임이 있다.
    Reopen,
}

/// 마법사가 바꾸는 설정 필드 하나.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SetupEdit {
    Language(String),
    Theme(String),
    FontFamily(String),
    FontSize(f32),
    /// 단축키는 프리셋을 고르면 묶음 전체가 바뀌므로 묶음 단위로 든다.
    Keybindings(Box<KeybindingSettings>),
    Shell(String),
    PluginFont(String, Option<crate::settings::FontOverride>),
    /// 6단계 플러그인별 설정 확인에서 고친 값.
    PluginSetting {
        plugin_id: String,
        key: String,
        value: PluginSettingValue,
    },
}

/// 같은 필드의 편집을 하나로 묶는 키.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum EditKey {
    Language,
    Theme,
    FontFamily,
    FontSize,
    Keybindings,
    Shell,
    PluginSetting(String, String),
    PluginFont(String),
}

impl SetupEdit {
    fn key(&self) -> EditKey {
        match self {
            Self::Language(_) => EditKey::Language,
            Self::Theme(_) => EditKey::Theme,
            Self::FontFamily(_) => EditKey::FontFamily,
            Self::FontSize(_) => EditKey::FontSize,
            Self::Keybindings(_) => EditKey::Keybindings,
            Self::Shell(_) => EditKey::Shell,
            Self::PluginFont(key, _) => EditKey::PluginFont(key.clone()),
            Self::PluginSetting { plugin_id, key, .. } => {
                EditKey::PluginSetting(plugin_id.clone(), key.clone())
            }
        }
    }

    /// 이 편집을 내는 단계. 건너뛰기는 그 단계의 편집을 버린다.
    fn step(&self) -> SetupStep {
        match self {
            Self::Language(_) => SetupStep::Language,
            Self::Theme(_) | Self::FontFamily(_) | Self::FontSize(_) => SetupStep::Appearance,
            Self::Keybindings(_) => SetupStep::Keybindings,
            Self::Shell(_) => SetupStep::Shell,
            Self::PluginSetting { .. } | Self::PluginFont(..) => SetupStep::Plugins,
        }
    }

    fn apply(&self, settings: &mut Settings) {
        match self {
            Self::Language(v) => settings.general.language.clone_from(v),
            Self::Theme(v) => settings.appearance.theme.clone_from(v),
            Self::FontFamily(v) => settings.appearance.default_font.font_family.clone_from(v),
            Self::FontSize(v) => settings.appearance.default_font.font_size = *v,
            Self::Keybindings(v) => settings.keybindings.clone_from(v),
            Self::Shell(v) => settings.general.shell.clone_from(v),
            Self::PluginFont(key, value) => {
                if let Some(value) = value {
                    settings
                        .appearance
                        .plugin_font_overrides
                        .insert(key.clone(), value.clone());
                } else {
                    settings.appearance.plugin_font_overrides.remove(key);
                }
            }
            Self::PluginSetting {
                plugin_id,
                key,
                value,
            } => {
                settings
                    .plugin_settings
                    .entry(plugin_id.clone())
                    .or_default()
                    .insert(key.clone(), value.clone());
            }
        }
    }

    /// `settings`가 이미 이 값을 갖는지.
    fn holds_in(&self, settings: &Settings) -> bool {
        match self {
            Self::Language(v) => settings.general.language == *v,
            Self::Theme(v) => settings.appearance.theme == *v,
            Self::FontFamily(v) => settings.appearance.default_font.font_family == *v,
            Self::FontSize(v) => settings.appearance.default_font.font_size == *v,
            Self::Keybindings(v) => settings.keybindings == **v,
            Self::Shell(v) => settings.general.shell == *v,
            Self::PluginFont(key, value) => {
                settings.appearance.plugin_font_overrides.get(key) == value.as_ref()
            }
            Self::PluginSetting {
                plugin_id,
                key,
                value,
            } => {
                settings
                    .plugin_settings
                    .get(plugin_id)
                    .and_then(|values| values.get(key))
                    == Some(value)
            }
        }
    }
}

/// 단계에서 바로 일어난 외부 효과. 기록만 하고 취소해도 되돌리지 않는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExternalEffect {
    #[cfg(any(unix, test))]
    CliPathLinked,
    /// macOS·Linux만 셸 rc에 줄을 더한다.
    #[cfg(unix)]
    RcLineAppended(PathBuf),
    /// Windows만 사용자 Path에 폴더를 더한다.
    #[cfg(any(windows, test))]
    UserPathAppended,
    PluginsInstalled(Vec<String>),
}

/// 설정 소유자에 넣은 마법사 완료 요청 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CommitTicket(u64);

/// 설정 소유자 쪽 포트. 실제 소유자는 일반 설정 제출과 마법사 완료를 같은 자리에서 직렬로 처리한다.
pub(crate) trait SettingsOwnerPort {
    /// 소유자에 마지막으로 제출한 설정. 없으면 소유자가 가진 바탕 설정.
    fn latest(&self) -> Settings;
    /// 마법사 완료 저장을 넣는다. 받은 요청의 번호를 돌려주고 접수를 거절하면 사유를 돌려준다.
    /// 실제 소유자는 저장이 확정되기 전에도 이 값을 마지막으로 제출한 설정으로 두고, 저장에 실패하면 되돌린다.
    fn submit_wizard(&mut self, settings: Settings) -> Result<u64, String>;
}

/// 소유자가 알리는 마법사 저장 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WizardSaveResult {
    /// 그 값으로 파일을 실제로 교체했다.
    Replaced,
    /// 뒤 요청에 대체되어 이 값으로는 교체하지 않았다. 뒤 요청의 성공을 이 요청의 성공으로 보지 않는다.
    Superseded,
    Failed(String),
}

/// 완료 요청을 넣지 못한 이유.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommitError {
    /// 앞 완료 요청의 결과를 기다리는 중이다.
    Busy,
    /// 병합한 설정이 런타임 검사를 통과하지 못했다. 저장하지 않는다.
    Invalid(String),
    /// 소유자가 접수를 거절했다.
    Rejected(String),
}

/// 저장 결과를 받은 뒤 할 일.
#[derive(Debug, Clone)]
pub(crate) enum CommitOutcome {
    /// 저장이 확정됐다. 호출자가 이 값으로 런타임에 적용하거나(Reopen) 부팅을 이어 간다(FirstRun).
    Committed(Box<Settings>),
    /// 저장하지 못했다. 단계에 머물고 다시 완료하거나 취소할 수 있다.
    Failed(String),
    /// 기다리는 요청이 아니다. 아무것도 하지 않는다.
    Stale,
}

/// 취소 뒤 호출자가 할 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CancelOutcome {
    /// 미리보기로 바꾼 표시 언어를 이 값으로 되돌린다.
    pub(crate) restore_language: Option<String>,
    /// 이미 소유자에 들어간 완료 요청. 취소해도 저장은 멈추지 않으므로 결과가 오면 처리한다.
    pub(crate) pending: Option<CommitTicket>,
}

#[derive(Debug, Clone)]
enum CommitState {
    Idle,
    Pending {
        ticket: CommitTicket,
        settings: Box<Settings>,
    },
}

/// 테마의 id, 기본색, 밝기, 테마 파일의 surface 색과 사용자가 고친 색을 옮긴다.
pub(crate) fn copy_theme(from: &AppearanceSettings, to: &mut AppearanceSettings) {
    to.theme.clone_from(&from.theme);
    to.theme_base.clone_from(&from.theme_base);
    to.theme_overrides.clone_from(&from.theme_overrides);
    to.theme_is_light = from.theme_is_light;
    to.theme_file_surfaces.clone_from(&from.theme_file_surfaces);
}

/// 마법사 한 번의 진행 상태.
#[derive(Debug, Clone)]
pub(crate) struct SetupWizard {
    step: SetupStep,
    origin: WizardOrigin,
    /// 연 때의 설정 사본. 단계별 현재 값과 취소 때 되돌릴 언어를 여기서 읽는다.
    base: Settings,
    edits: BTreeMap<EditKey, SetupEdit>,
    effects: Vec<ExternalEffect>,
    commit: CommitState,
}

impl SetupWizard {
    pub(crate) fn new(origin: WizardOrigin, base: Settings) -> Self {
        Self {
            step: SetupStep::Language,
            origin,
            base,
            edits: BTreeMap::new(),
            effects: Vec::new(),
            commit: CommitState::Idle,
        }
    }

    pub(crate) fn step(&self) -> SetupStep {
        self.step
    }

    pub(crate) fn origin(&self) -> WizardOrigin {
        self.origin
    }

    pub(crate) fn is_pending(&self) -> bool {
        matches!(self.commit, CommitState::Pending { .. })
    }

    pub(crate) fn next(&mut self) {
        self.step = self.step.following();
    }

    pub(crate) fn back(&mut self) {
        self.step = self.step.preceding();
    }

    /// 지금 단계의 편집을 버리고 다음 단계로 간다.
    pub(crate) fn skip(&mut self) {
        let step = self.step;
        self.edits.retain(|_, edit| edit.step() != step);
        self.next();
    }

    /// 편집을 넣는다. 연 때의 값과 같아지면 편집을 지워 다른 저장이 바꾼 값을 덮지 않게 한다.
    pub(crate) fn edit(&mut self, edit: SetupEdit) -> Result<(), CommitError> {
        if self.is_pending() {
            return Err(CommitError::Busy);
        }
        if edit.holds_in(&self.base) {
            self.edits.remove(&edit.key());
        } else {
            self.edits.insert(edit.key(), edit);
        }
        Ok(())
    }

    /// 연 때의 테마와 색을 `appearance`의 것으로 바꾼다. 연 때의 테마가 없어졌을 때 쓴다. 골라 둔 다른 테마는 남는다.
    pub(crate) fn replace_opened_theme(&mut self, appearance: &AppearanceSettings) {
        copy_theme(appearance, &mut self.base.appearance);
        let base = &self.base;
        self.edits
            .retain(|key, edit| *key != EditKey::Theme || !edit.holds_in(base));
    }

    /// 연 때의 값에 편집을 덮은 값. 단계 화면이 현재 값을 보이는 데 쓴다.
    pub(crate) fn preview(&self) -> Settings {
        let mut settings = self.base.clone();
        self.apply_edits(&mut settings);
        settings
    }

    /// 미리보기로 보일 표시 언어.
    pub(crate) fn preview_language(&self) -> &str {
        match self.edits.get(&EditKey::Language) {
            Some(SetupEdit::Language(language)) => language,
            _ => &self.base.general.language,
        }
    }

    pub(crate) fn record_effect(&mut self, effect: ExternalEffect) {
        self.effects.push(effect);
    }

    pub(crate) fn effects(&self) -> &[ExternalEffect] {
        &self.effects
    }

    fn apply_edits(&self, settings: &mut Settings) {
        for edit in self.edits.values() {
            edit.apply(settings);
        }
    }

    /// 소유자의 최신값 위에 편집한 필드만 덮고, 런타임 검사를 통과하면 완료 저장을 넣는다. 편집은 테마의 id만
    /// 덮으므로 저장할 테마와 색은 `put_theme`이 넣는다. 결과는 [`Self::on_commit_result`]로 받는다.
    pub(crate) fn commit(
        &mut self,
        owner: &mut dyn SettingsOwnerPort,
        put_theme: impl FnOnce(&mut AppearanceSettings),
    ) -> Result<CommitTicket, CommitError> {
        if self.is_pending() {
            return Err(CommitError::Busy);
        }
        let mut settings = owner.latest();
        self.apply_edits(&mut settings);
        put_theme(&mut settings.appearance);
        settings.validate_runtime().map_err(CommitError::Invalid)?;
        let id = owner
            .submit_wizard(settings.clone())
            .map_err(CommitError::Rejected)?;
        let ticket = CommitTicket(id);
        self.commit = CommitState::Pending {
            ticket,
            settings: Box::new(settings),
        };
        Ok(ticket)
    }

    /// 기다리던 요청의 결과를 반영한다. 파일을 실제로 그 값으로 교체한 경우만 성공이다.
    pub(crate) fn on_commit_result(
        &mut self,
        ticket: CommitTicket,
        result: WizardSaveResult,
    ) -> CommitOutcome {
        let CommitState::Pending {
            ticket: waiting, ..
        } = &self.commit
        else {
            return CommitOutcome::Stale;
        };
        if *waiting != ticket {
            return CommitOutcome::Stale;
        }
        let CommitState::Pending { settings, .. } =
            std::mem::replace(&mut self.commit, CommitState::Idle)
        else {
            return CommitOutcome::Stale;
        };
        match result {
            WizardSaveResult::Replaced => {
                self.step = SetupStep::Done;
                CommitOutcome::Committed(settings)
            }
            WizardSaveResult::Superseded => {
                CommitOutcome::Failed("the wizard save was superseded".to_owned())
            }
            WizardSaveResult::Failed(reason) => CommitOutcome::Failed(reason),
        }
    }

    /// 설정 편집을 버린다. 외부 효과와 이미 넣은 완료 요청은 그대로 둔다.
    pub(crate) fn cancel(&mut self) -> CancelOutcome {
        let restore_language = (self.preview_language() != self.base.general.language)
            .then(|| self.base.general.language.clone());
        self.edits.clear();
        let pending = match &self.commit {
            CommitState::Pending { ticket, .. } => Some(*ticket),
            CommitState::Idle => None,
        };
        CancelOutcome {
            restore_language,
            pending,
        }
    }
}

#[cfg(test)]
#[path = "tests/wizard_tests.rs"]
mod tests;
