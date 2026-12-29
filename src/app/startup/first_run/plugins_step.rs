//! 6단계 플러그인 설치의 상태 계약. 동봉 후보는 고르지 않아도 모두 설치하고, Tasty Hub에서 받은 것을 같은 묶음에
//! 넣는다. 묶음은 OS 인증 한 번으로 설치하고, 승인 전에는 설치하지 않는다. 인증 불일치 항목은 OS 인증 전에 빼고
//! 사유를 남긴다. 설치할 것이 없으면 인증을 요청하지 않는다.
//! OS 인증과 묶음 설치는 [`BundleInstallPort`]가 맡는다. 인증은 UI 루프 밖 작업에서 돌고 결과는
//! [`PluginsStep::on_auth_result`]로 받는다. 설치와 기록 저장은 bundle 모듈이 맡는다.
//! 플러그인별 설정 초안과 그 선언 판정 결과도 이 단계가 든다. 판정은 [`SettingsDraftPort`]가 하고, 이
//! 단계는 돌려받은 결과를 유지하기만 한다.

use std::collections::BTreeMap;

use crate::app::startup::first_run::wizard::ExternalEffect;
use crate::settings::PluginSettingValue;

use tasty_host_plugin::install_approval::{ApprovalReply, AuthResult, Operation, Origin, Request};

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
    /// 묶음의 OS 인증을 UI 루프 밖에서 시작한다.
    fn request_authorization(&mut self, request: Request);
    /// 승인 뒤 묶음을 설치하고 설치된 항목을 돌려준다. 설치만 하고 실행하지 않는다.
    fn install(
        &mut self,
        _reply: ApprovalReply,
        packages: &BTreeMap<String, String>,
    ) -> Result<Vec<String>, String>;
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
    candidates: BTreeMap<String, String>,
    pending: Option<Request>,
    auth: AuthState,
    installed: Vec<String>,
    install_error: Option<String>,
    settings_drafts: BTreeMap<String, SettingsDraft>,
}

impl PluginsStep {
    /// `candidates`는 설치할 수 있는 동봉 플러그인의 id와 버전이다.
    pub(crate) fn new(candidates: BTreeMap<String, String>) -> Self {
        Self {
            candidates,
            pending: None,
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

    /// 기존 설정까지 포함한 현재 화면의 값으로 판정한다. 뒤로 가서 편집을 버리면
    /// 이전 초안에만 있던 키가 다음 검토에 섞이지 않는다.
    pub(crate) fn review_settings(
        &mut self,
        plugin_id: &str,
        values: &DraftValues,
        port: &mut dyn SettingsDraftPort,
    ) -> &DraftVerdict {
        if self
            .settings_drafts
            .get(plugin_id)
            .is_none_or(|draft| draft.values != *values)
        {
            let verdict = port.check(plugin_id, values);
            self.settings_drafts.insert(
                plugin_id.to_owned(),
                SettingsDraft {
                    values: values.clone(),
                    verdict,
                },
            );
        }
        &self.settings_drafts[plugin_id].verdict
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

    pub(crate) fn candidates(&self) -> &BTreeMap<String, String> {
        &self.candidates
    }
    /// 아직 설치하지 않은 동봉 후보의 id와 버전.
    pub(crate) fn pending(&self) -> BTreeMap<String, String> {
        self.candidates
            .iter()
            .filter(|(id, _)| !self.installed.contains(id))
            .map(|(id, version)| (id.clone(), version.clone()))
            .collect()
    }

    /// 설치하지 않은 동봉 후보와 `received`(Tasty Hub에서 받은 것의 id와 버전)의 인증을 시작한다. 실패·취소·인증
    /// 불가 뒤 다시 부르면 재시도다.
    pub(crate) fn start(
        &mut self,
        received: &BTreeMap<String, String>,
        port: &mut dyn BundleInstallPort,
    ) -> StartOutcome {
        if self.auth == AuthState::Waiting {
            return StartOutcome::Busy;
        }
        self.auth = AuthState::Idle;
        self.install_error = None;
        let mut packages = self.pending();
        packages.extend(received.clone());
        if packages.is_empty() {
            return StartOutcome::NothingToInstall;
        }
        self.auth = AuthState::Waiting;
        let request = Request::new(Operation::Install, Origin::Host, packages);
        self.pending = Some(request.clone());
        port.request_authorization(request);
        StartOutcome::Waiting
    }

    /// 인증 결과를 반영한다. 승인이면 그때 묶음을 설치하고 설치 효과를 돌려준다.
    pub(crate) fn on_auth_result(
        &mut self,
        reply: ApprovalReply,
        port: &mut dyn BundleInstallPort,
    ) -> Option<ExternalEffect> {
        let result = self.pending.as_ref()?.inspect(&reply)?.clone();
        let request = self.pending.take()?;
        let approved = result == AuthResult::Approved;
        self.auth = AuthState::Done(result);
        if !approved {
            return None;
        }
        match port.install(reply, request.packages()) {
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
        requests: Vec<Request>,
        installs: Vec<Vec<String>>,
        fail_install: bool,
    }

    impl BundleInstallPort for FakeBundle {
        fn request_authorization(&mut self, request: Request) {
            self.auth_requests
                .push(request.packages().keys().cloned().collect());
            self.requests.push(request);
        }

        fn install(
            &mut self,
            _reply: ApprovalReply,
            packages: &BTreeMap<String, String>,
        ) -> Result<Vec<String>, String> {
            assert_eq!(packages, self.requests.last().unwrap().packages());
            let ids: Vec<_> = packages.keys().cloned().collect();
            self.installs.push(ids.to_vec());
            if self.fail_install {
                return Err("disk full".to_owned());
            }
            Ok(ids)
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

    fn packages(names: &[&str]) -> BTreeMap<String, String> {
        ids(names)
            .into_iter()
            .map(|id| (id, "1.0.0".to_owned()))
            .collect()
    }
    fn reply(port: &FakeBundle, result: AuthResult) -> ApprovalReply {
        port.requests.last().unwrap().clone().finish(result)
    }

    #[test]
    fn an_old_reply_cannot_authorize_a_retry_or_another_batch() {
        let mut step = PluginsStep::new(packages(&["a"]));
        let mut port = FakeBundle::default();
        step.start(&packages(&["b"]), &mut port);
        let late = reply(&port, AuthResult::Approved);
        step.on_auth_result(reply(&port, AuthResult::Cancelled), &mut port);
        step.start(&BTreeMap::new(), &mut port);
        assert_eq!(step.on_auth_result(late, &mut port), None);
        assert_eq!(step.auth(), &AuthState::Waiting);
        assert!(port.installs.is_empty());
        step.on_auth_result(reply(&port, AuthResult::Approved), &mut port);
        assert_eq!(port.installs, [ids(&["a"])]);
    }

    /// 동봉과 Tasty Hub에서 받은 것은 인증 한 번으로 함께 설치한다.
    #[test]
    fn bundled_and_received_plugins_share_one_prompt() {
        let mut step = PluginsStep::new(packages(&["bundled"]));
        let mut port = FakeBundle::default();
        assert_eq!(
            step.start(&packages(&["received"]), &mut port),
            StartOutcome::Waiting
        );
        let effect = step.on_auth_result(reply(&port, AuthResult::Approved), &mut port);
        let both = ids(&["bundled", "received"]);
        assert_eq!(port.auth_requests, std::slice::from_ref(&both));
        assert_eq!(effect, Some(ExternalEffect::PluginsInstalled(both.clone())));
        assert_eq!(step.installed(), both);
        assert!(step.pending().is_empty());
    }

    /// V-f4: 둘이면 인증 1회, 승인 뒤 설치 2.
    #[test]
    fn two_candidates_ask_once_and_install_both_after_approval() {
        let mut step = PluginsStep::new(packages(&["claude", "codex"]));
        let mut port = FakeBundle::default();
        assert_eq!(
            step.start(&BTreeMap::new(), &mut port),
            StartOutcome::Waiting
        );
        assert!(port.installs.is_empty(), "nothing before approval");
        assert_eq!(step.start(&BTreeMap::new(), &mut port), StartOutcome::Busy);
        let effect = step.on_auth_result(reply(&port, AuthResult::Approved), &mut port);
        assert_eq!(port.auth_requests, [ids(&["claude", "codex"])]);
        assert_eq!(port.installs, [ids(&["claude", "codex"])]);
        assert_eq!(
            effect,
            Some(ExternalEffect::PluginsInstalled(ids(&["claude", "codex"])))
        );
        assert_eq!(step.installed(), ids(&["claude", "codex"]));
        assert_eq!(step.auth(), &AuthState::Done(AuthResult::Approved));
    }

    /// V-f4: 설치할 것이 없으면 인증을 요청하지 않는다.
    #[test]
    fn nothing_to_install_asks_nothing() {
        let mut step = PluginsStep::new(BTreeMap::new());
        let mut port = FakeBundle::default();
        assert_eq!(
            step.start(&BTreeMap::new(), &mut port),
            StartOutcome::NothingToInstall
        );
        assert!(port.auth_requests.is_empty());
    }

    /// V-f4: 취소·실패·인증 불가면 설치하지 않고 다시 시작하면 재시도한다.
    #[test]
    fn a_refused_authorization_installs_nothing_and_can_retry() {
        for refused in [
            AuthResult::Cancelled,
            AuthResult::Failed("x".to_owned()),
            AuthResult::Unavailable("no agent".to_owned()),
        ] {
            let mut step = PluginsStep::new(packages(&["a"]));
            let mut port = FakeBundle::default();
            step.start(&BTreeMap::new(), &mut port);
            assert_eq!(
                step.on_auth_result(reply(&port, refused.clone()), &mut port),
                None
            );
            assert!(port.installs.is_empty(), "{refused:?}");
            assert_eq!(step.auth(), &AuthState::Done(refused));
            assert_eq!(
                step.start(&BTreeMap::new(), &mut port),
                StartOutcome::Waiting
            );
            assert_eq!(port.auth_requests.len(), 2);
        }
    }

    #[test]
    fn an_install_failure_keeps_the_reason_and_installs_nothing() {
        let mut step = PluginsStep::new(packages(&["a"]));
        let mut port = FakeBundle {
            fail_install: true,
            ..FakeBundle::default()
        };
        step.start(&BTreeMap::new(), &mut port);
        assert_eq!(
            step.on_auth_result(reply(&port, AuthResult::Approved), &mut port),
            None
        );
        assert_eq!(step.install_error(), Some("disk full"));
        assert!(step.installed().is_empty());
    }

    /// 이미 설치한 항목은 다시 인증·설치하지 않는다. 결과는 기다릴 때만 받는다.
    #[test]
    fn installed_items_are_not_asked_again() {
        let mut step = PluginsStep::new(packages(&["a"]));
        let mut port = FakeBundle::default();
        let unrelated = Request::new(Operation::Install, Origin::Host, packages(&["a"]));
        assert_eq!(
            step.on_auth_result(unrelated.finish(AuthResult::Approved), &mut port),
            None
        );
        step.start(&BTreeMap::new(), &mut port);
        step.on_auth_result(reply(&port, AuthResult::Approved), &mut port);
        assert_eq!(
            step.start(&BTreeMap::new(), &mut port),
            StartOutcome::NothingToInstall
        );
        assert_eq!(port.auth_requests.len(), 1);
    }

    /// 대역 판정 결과가 플러그인별로 남고, 편집하면 그 플러그인의 결과만 바뀐다.
    #[test]
    fn a_setting_edit_rechecks_only_that_plugin() {
        let mut step = PluginsStep::new(packages(&["a", "b"]));
        let mut port = FakeDeclarations::default();
        let negative =
            |key: &str| DraftVerdict::Invalid(vec![(key.to_owned(), "negative".to_owned())]);
        let depth = |n| DraftValues::from([("depth".into(), PluginSettingValue::Integer(n))]);
        let verdict = step.review_settings("a", &depth(-1), &mut port).clone();
        assert_eq!(verdict, negative("depth"));
        step.review_settings(
            "b",
            &DraftValues::from([("width".into(), PluginSettingValue::Integer(-2))]),
            &mut port,
        );
        assert_eq!(step.settings_drafts()["a"].verdict, negative("depth"));
        assert_eq!(step.settings_drafts()["b"].verdict, negative("width"));

        step.review_settings("a", &depth(3), &mut port);
        assert_eq!(port.checks, ids(&["a", "b", "a"]));
        let a = &step.settings_drafts()["a"];
        assert_eq!(a.verdict, DraftVerdict::Valid);
        assert_eq!(a.values["depth"], PluginSettingValue::Integer(3));
        let b = &step.settings_drafts()["b"];
        assert_eq!(b.verdict, negative("width"));
        assert_eq!(b.values["width"], PluginSettingValue::Integer(-2));
    }

    #[test]
    fn review_checks_unedited_values_and_drops_discarded_edits() {
        let mut step = PluginsStep::new(packages(&["a"]));
        let mut port = FakeDeclarations::default();
        let mut values = DraftValues::from([
            ("stored".into(), PluginSettingValue::Integer(-1)),
            ("edited".into(), PluginSettingValue::Integer(3)),
        ]);
        for _ in 0..2 {
            assert!(matches!(
                step.review_settings("a", &values, &mut port),
                DraftVerdict::Invalid(_)
            ));
        }
        values.remove("stored");
        assert_eq!(
            step.review_settings("a", &values, &mut port),
            &DraftVerdict::Valid
        );
        assert_eq!(port.checks, ids(&["a", "a"]));
        assert_eq!(step.settings_drafts()["a"].values, values);
    }
}
