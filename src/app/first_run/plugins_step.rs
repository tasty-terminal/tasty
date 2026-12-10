//! 6단계 동봉 플러그인 설치의 상태 계약. 고른 묶음은 OS 인증 한 번으로 설치하고, 승인 전에는 설치하지
//! 않는다. 인증 불일치 항목은 OS 인증 전에 빼고 사유를 남긴다. 고른 것이 없으면 인증을 요청하지 않는다.
//! OS 인증과 묶음 설치는 [`BundleInstallPort`]가 맡는다. 인증은 UI 루프 밖 작업에서 돌고 결과는
//! [`PluginsStep::on_auth_result`]로 받는다. 실제 포트 연결은 승인 설치 흐름이 들어온 뒤다.
//! 플러그인별 설정 초안과 그 선언 판정 결과도 이 단계가 든다. 판정은 [`SettingsDraftPort`]가 하고, 이
//! 단계는 돌려받은 결과를 유지하기만 한다.

use std::collections::{BTreeMap, BTreeSet};

use crate::app::first_run::wizard::ExternalEffect;
use crate::settings::PluginSettingValue;

/// OS 인증 한 번의 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AuthResult {
    Approved,
    Cancelled,
    Failed(String),
    /// 이 환경에서 인증 수단을 쓸 수 없다.
    Unavailable(String),
}

/// 인증 진행 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AuthState {
    Idle,
    /// 인증 결과를 기다린다. 이 동안 다시 시작하지 않는다.
    Waiting,
    Done(AuthResult),
}

/// OS 인증과 묶음 설치 포트.
pub(crate) trait BundleInstallPort {
    /// 고른 묶음의 OS 인증을 UI 루프 밖에서 시작한다.
    fn request_authorization(&mut self, ids: &[String]);
    /// 승인 뒤 묶음을 설치하고 설치된 항목을 돌려준다. 설치만 하고 실행하지 않는다.
    fn install(&mut self, ids: &[String]) -> Result<Vec<String>, String>;
}

/// 플러그인 하나의 설정 초안 값. 키는 저장 키다.
pub(crate) type DraftValues = BTreeMap<String, PluginSettingValue>;

/// 설정 초안의 선언 판정 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DraftVerdict {
    /// 선언과 맞는다.
    Valid,
    /// 선언과 맞지 않는 키와 사유.
    Invalid(Vec<(String, String)>),
}

/// 플러그인 하나의 설정 초안과 마지막 판정 결과.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SettingsDraft {
    pub(crate) values: DraftValues,
    pub(crate) verdict: DraftVerdict,
}

/// 설정 초안을 플러그인 선언과 대조하는 포트.
pub(crate) trait SettingsDraftPort {
    fn check(&mut self, plugin_id: &str, values: &DraftValues) -> DraftVerdict;
}

/// [`PluginsStep::start`]의 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StartOutcome {
    /// 설치할 것이 없어 인증 없이 다음 단계로 간다.
    NothingToInstall,
    /// 인증을 요청했다.
    Waiting,
    /// 앞 인증 결과를 기다리는 중이다.
    Busy,
}

/// 6단계 상태.
#[derive(Debug, Clone)]
pub(crate) struct PluginsStep {
    candidates: Vec<String>,
    selection: BTreeSet<String>,
    excluded: Vec<(String, String)>,
    auth: AuthState,
    installed: Vec<String>,
    install_error: Option<String>,
    settings_drafts: BTreeMap<String, SettingsDraft>,
}

impl PluginsStep {
    /// 후보는 기본으로 모두 고른다. `excluded`는 인증 불일치로 뺀 항목과 사유다.
    pub(crate) fn new(candidates: Vec<String>, excluded: Vec<(String, String)>) -> Self {
        let candidates: Vec<String> = candidates
            .into_iter()
            .filter(|id| !excluded.iter().any(|(out, _)| out == id))
            .collect();
        Self {
            selection: candidates.iter().cloned().collect(),
            candidates,
            excluded,
            auth: AuthState::Idle,
            installed: Vec::new(),
            install_error: None,
            settings_drafts: BTreeMap::new(),
        }
    }

    /// 플러그인별 설정 초안과 판정 결과.
    pub(crate) fn settings_drafts(&self) -> &BTreeMap<String, SettingsDraft> {
        &self.settings_drafts
    }

    /// 플러그인 하나의 초안 값을 고치고 그 플러그인만 다시 판정한다. 판정 결과를 돌려준다.
    pub(crate) fn edit_setting(
        &mut self,
        plugin_id: &str,
        key: &str,
        value: PluginSettingValue,
        port: &mut dyn SettingsDraftPort,
    ) -> &DraftVerdict {
        let mut values = self
            .settings_drafts
            .remove(plugin_id)
            .map(|draft| draft.values)
            .unwrap_or_default();
        values.insert(key.to_owned(), value);
        let verdict = port.check(plugin_id, &values);
        &self
            .settings_drafts
            .entry(plugin_id.to_owned())
            .or_insert(SettingsDraft { values, verdict })
            .verdict
    }

    pub(crate) fn excluded(&self) -> &[(String, String)] {
        &self.excluded
    }

    pub(crate) fn auth(&self) -> &AuthState {
        &self.auth
    }

    pub(crate) fn installed(&self) -> &[String] {
        &self.installed
    }

    pub(crate) fn install_error(&self) -> Option<&str> {
        self.install_error.as_deref()
    }

    /// 후보 하나를 고르거나 뺀다. 인증을 기다리는 동안에는 바꾸지 않는다.
    pub(crate) fn set_selected(&mut self, id: &str, selected: bool) {
        if self.auth == AuthState::Waiting || !self.candidates.iter().any(|c| c == id) {
            return;
        }
        if selected {
            self.selection.insert(id.to_owned());
        } else {
            self.selection.remove(id);
        }
    }

    pub(crate) fn set_all(&mut self, selected: bool) {
        if self.auth == AuthState::Waiting {
            return;
        }
        self.selection = if selected {
            self.candidates.iter().cloned().collect()
        } else {
            BTreeSet::new()
        };
    }

    fn pending_ids(&self) -> Vec<String> {
        self.selection
            .iter()
            .filter(|id| !self.installed.contains(id))
            .cloned()
            .collect()
    }

    /// 고른 묶음의 인증을 시작한다. 실패·취소·인증 불가 뒤 다시 부르면 재시도다.
    pub(crate) fn start(&mut self, port: &mut dyn BundleInstallPort) -> StartOutcome {
        if self.auth == AuthState::Waiting {
            return StartOutcome::Busy;
        }
        let ids = self.pending_ids();
        if ids.is_empty() {
            return StartOutcome::NothingToInstall;
        }
        self.auth = AuthState::Waiting;
        self.install_error = None;
        port.request_authorization(&ids);
        StartOutcome::Waiting
    }

    /// 인증 결과를 반영한다. 승인이면 그때 고른 묶음을 설치하고 설치 효과를 돌려준다.
    pub(crate) fn on_auth_result(
        &mut self,
        result: AuthResult,
        port: &mut dyn BundleInstallPort,
    ) -> Option<ExternalEffect> {
        if self.auth != AuthState::Waiting {
            return None;
        }
        let approved = result == AuthResult::Approved;
        self.auth = AuthState::Done(result);
        if !approved {
            return None;
        }
        match port.install(&self.pending_ids()) {
            Ok(ids) if ids.is_empty() => None,
            Ok(ids) => {
                self.installed.extend(ids.iter().cloned());
                Some(ExternalEffect::PluginsInstalled(ids))
            }
            Err(reason) => {
                self.install_error = Some(reason);
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 인증·설치 대역. 인증 요청과 설치 호출을 센다.
    #[derive(Default)]
    struct FakeBundle {
        auth_requests: Vec<Vec<String>>,
        installs: Vec<Vec<String>>,
        fail_install: bool,
    }

    impl BundleInstallPort for FakeBundle {
        fn request_authorization(&mut self, ids: &[String]) {
            self.auth_requests.push(ids.to_vec());
        }

        fn install(&mut self, ids: &[String]) -> Result<Vec<String>, String> {
            self.installs.push(ids.to_vec());
            if self.fail_install {
                return Err("disk full".to_owned());
            }
            Ok(ids.to_vec())
        }
    }

    /// 선언 판정 대역. 정수가 음수면 맞지 않는다고 판정하고, 판정 요청을 센다.
    #[derive(Default)]
    struct FakeDeclarations {
        checks: Vec<String>,
    }

    impl SettingsDraftPort for FakeDeclarations {
        fn check(&mut self, plugin_id: &str, values: &DraftValues) -> DraftVerdict {
            self.checks.push(plugin_id.to_owned());
            let bad: Vec<(String, String)> = values
                .iter()
                .filter(|(_, value)| matches!(value, PluginSettingValue::Integer(n) if *n < 0))
                .map(|(key, _)| (key.clone(), "negative".to_owned()))
                .collect();
            if bad.is_empty() {
                DraftVerdict::Valid
            } else {
                DraftVerdict::Invalid(bad)
            }
        }
    }

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    /// V-f4: 둘을 고르면 인증 1회, 승인 뒤 설치 2.
    #[test]
    fn two_selected_ask_once_and_install_both_after_approval() {
        let mut step = PluginsStep::new(ids(&["claude", "codex"]), Vec::new());
        let mut port = FakeBundle::default();
        assert_eq!(step.start(&mut port), StartOutcome::Waiting);
        assert!(port.installs.is_empty(), "nothing before approval");
        assert_eq!(step.start(&mut port), StartOutcome::Busy);
        let effect = step.on_auth_result(AuthResult::Approved, &mut port);
        assert_eq!(port.auth_requests, [ids(&["claude", "codex"])]);
        assert_eq!(port.installs, [ids(&["claude", "codex"])]);
        assert_eq!(
            effect,
            Some(ExternalEffect::PluginsInstalled(ids(&["claude", "codex"])))
        );
        assert_eq!(step.installed(), ids(&["claude", "codex"]));
        assert_eq!(step.auth(), &AuthState::Done(AuthResult::Approved));
    }

    /// V-f4: 모두 인증 불일치로 빠지면 인증을 요청하지 않는다.
    #[test]
    fn all_excluded_asks_nothing() {
        let excluded = vec![("a".to_owned(), "mismatch".to_owned())];
        let mut step = PluginsStep::new(ids(&["a"]), excluded.clone());
        let mut port = FakeBundle::default();
        assert_eq!(step.start(&mut port), StartOutcome::NothingToInstall);
        assert!(port.auth_requests.is_empty());
        assert_eq!(step.excluded(), excluded);
    }

    /// V-f4: 빈 선택은 인증을 요청하지 않는다. 빠진 항목은 골라도 들어가지 않는다.
    #[test]
    fn an_empty_selection_asks_nothing() {
        let excluded = vec![("bad".to_owned(), "mismatch".to_owned())];
        let mut step = PluginsStep::new(ids(&["a", "b", "bad"]), excluded);
        step.set_all(false);
        step.set_selected("bad", true);
        let mut port = FakeBundle::default();
        assert_eq!(step.start(&mut port), StartOutcome::NothingToInstall);
        assert!(port.auth_requests.is_empty());
        step.set_selected("b", true);
        step.start(&mut port);
        assert_eq!(port.auth_requests, [ids(&["b"])]);
    }

    /// V-f4: 취소·실패·인증 불가면 설치하지 않고 다시 시작하면 재시도한다.
    #[test]
    fn a_refused_authorization_installs_nothing_and_can_retry() {
        for refused in [
            AuthResult::Cancelled,
            AuthResult::Failed("x".to_owned()),
            AuthResult::Unavailable("no agent".to_owned()),
        ] {
            let mut step = PluginsStep::new(ids(&["a"]), Vec::new());
            let mut port = FakeBundle::default();
            step.start(&mut port);
            assert_eq!(step.on_auth_result(refused.clone(), &mut port), None);
            assert!(port.installs.is_empty(), "{refused:?}");
            assert_eq!(step.auth(), &AuthState::Done(refused));
            assert_eq!(step.start(&mut port), StartOutcome::Waiting);
            assert_eq!(port.auth_requests.len(), 2);
        }
    }

    #[test]
    fn the_selection_is_frozen_while_waiting() {
        let mut step = PluginsStep::new(ids(&["a", "b"]), Vec::new());
        let mut port = FakeBundle::default();
        step.start(&mut port);
        step.set_selected("b", false);
        step.set_all(false);
        step.on_auth_result(AuthResult::Approved, &mut port);
        assert_eq!(port.installs, [ids(&["a", "b"])]);
    }

    #[test]
    fn an_install_failure_keeps_the_reason_and_installs_nothing() {
        let mut step = PluginsStep::new(ids(&["a"]), Vec::new());
        let mut port = FakeBundle {
            fail_install: true,
            ..FakeBundle::default()
        };
        step.start(&mut port);
        assert_eq!(step.on_auth_result(AuthResult::Approved, &mut port), None);
        assert_eq!(step.install_error(), Some("disk full"));
        assert!(step.installed().is_empty());
    }

    /// 이미 설치한 항목은 다시 인증·설치하지 않는다. 결과는 기다릴 때만 받는다.
    #[test]
    fn installed_items_are_not_asked_again() {
        let mut step = PluginsStep::new(ids(&["a"]), Vec::new());
        let mut port = FakeBundle::default();
        assert_eq!(step.on_auth_result(AuthResult::Approved, &mut port), None);
        step.start(&mut port);
        step.on_auth_result(AuthResult::Approved, &mut port);
        assert_eq!(step.start(&mut port), StartOutcome::NothingToInstall);
        assert_eq!(port.auth_requests.len(), 1);
    }

    /// 대역 판정 결과가 플러그인별로 남고, 편집하면 그 플러그인의 결과만 바뀐다.
    #[test]
    fn a_setting_edit_rechecks_only_that_plugin() {
        let mut step = PluginsStep::new(ids(&["a", "b"]), Vec::new());
        let mut port = FakeDeclarations::default();
        let negative =
            |key: &str| DraftVerdict::Invalid(vec![(key.to_owned(), "negative".to_owned())]);
        let verdict = step
            .edit_setting("a", "depth", PluginSettingValue::Integer(-1), &mut port)
            .clone();
        assert_eq!(verdict, negative("depth"));
        step.edit_setting("b", "width", PluginSettingValue::Integer(-2), &mut port);
        assert_eq!(step.settings_drafts()["a"].verdict, negative("depth"));
        assert_eq!(step.settings_drafts()["b"].verdict, negative("width"));

        step.edit_setting("a", "depth", PluginSettingValue::Integer(3), &mut port);
        assert_eq!(port.checks, ids(&["a", "b", "a"]));
        let a = &step.settings_drafts()["a"];
        assert_eq!(a.verdict, DraftVerdict::Valid);
        assert_eq!(a.values["depth"], PluginSettingValue::Integer(3));
        let b = &step.settings_drafts()["b"];
        assert_eq!(b.verdict, negative("width"));
        assert_eq!(b.values["width"], PluginSettingValue::Integer(-2));
    }
}
