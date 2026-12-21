use super::*;

/// 설정 소유자 대역. 최신값과 받은 완료 요청을 기록한다.
#[derive(Default)]
struct FakeOwner {
    latest: Settings,
    submitted: Vec<Settings>,
    reject: Option<String>,
}

impl SettingsOwnerPort for FakeOwner {
    fn latest(&self) -> Settings {
        self.latest.clone()
    }

    fn submit_wizard(&mut self, settings: Settings) -> Result<u64, String> {
        if let Some(reason) = &self.reject {
            return Err(reason.clone());
        }
        self.submitted.push(settings);
        Ok(self.submitted.len() as u64)
    }
}

fn base() -> Settings {
    let mut settings = Settings::default();
    settings.general.language = "en".to_owned();
    settings.appearance.theme = "Base".to_owned();
    settings
}

fn reopened() -> (SetupWizard, FakeOwner) {
    let owner = FakeOwner {
        latest: base(),
        ..FakeOwner::default()
    };
    (SetupWizard::new(WizardOrigin::Reopen, base()), owner)
}

#[test]
fn steps_follow_the_fixed_order_and_stop_at_both_ends() {
    let mut wizard = SetupWizard::new(WizardOrigin::FirstRun, base());
    assert_eq!(wizard.origin(), WizardOrigin::FirstRun);
    wizard.back();
    assert_eq!(wizard.step(), SetupStep::Language);
    let mut seen = vec![wizard.step()];
    for _ in 0..10 {
        wizard.next();
        if seen.last() != Some(&wizard.step()) {
            seen.push(wizard.step());
        }
    }
    assert_eq!(seen, SetupStep::ORDER);
    wizard.back();
    assert_eq!(wizard.step(), SetupStep::Plugins);
}

/// V-f1: 다시 열고 고친 뒤 취소하면 저장 요청이 없고 편집이 사라진다.
#[test]
fn cancel_saves_nothing_and_drops_the_edits() {
    let (mut wizard, owner) = reopened();
    wizard.edit(SetupEdit::Theme("Other".to_owned())).unwrap();
    let outcome = wizard.cancel();
    assert!(owner.submitted.is_empty());
    assert_eq!(outcome.pending, None);
    assert_eq!(wizard.preview().appearance.theme, "Base");
}

/// 외부 효과는 기록만 하고 취소가 되돌리지 않는다.
#[test]
fn cancel_keeps_the_external_effects() {
    let (mut wizard, _) = reopened();
    wizard.record_effect(ExternalEffect::CliPathLinked);
    wizard.record_effect(ExternalEffect::PluginsInstalled(vec!["a".to_owned()]));
    wizard.cancel();
    assert_eq!(
        wizard.effects(),
        [
            ExternalEffect::CliPathLinked,
            ExternalEffect::PluginsInstalled(vec!["a".to_owned()])
        ]
    );
}

/// V-f3e: 언어 미리보기 뒤 취소하면 원래 언어로 되돌린다.
#[test]
fn cancel_restores_the_previewed_language() {
    let (mut wizard, _) = reopened();
    assert_eq!(wizard.cancel().restore_language, None);
    wizard.edit(SetupEdit::Language("ko".to_owned())).unwrap();
    assert_eq!(wizard.preview_language(), "ko");
    assert_eq!(wizard.cancel().restore_language.as_deref(), Some("en"));
    assert_eq!(wizard.preview_language(), "en");
}

/// V-f3b: 다시 연 동안 다른 저장이 바꾼 값은 남고 마법사가 고친 필드만 덮는다.
#[test]
fn commit_overlays_only_the_edited_fields_on_the_latest_settings() {
    let (mut wizard, mut owner) = reopened();
    owner.latest.appearance.tab_width = 321.0;
    owner.latest.appearance.theme = "ChangedElsewhere".to_owned();
    wizard
        .edit(SetupEdit::Shell("/bin/zsh".to_owned()))
        .unwrap();
    wizard.commit(&mut owner, |_| {}).unwrap();
    let saved = &owner.submitted[0];
    assert_eq!(saved.appearance.tab_width, 321.0);
    assert_eq!(saved.appearance.theme, "ChangedElsewhere");
    assert_eq!(saved.general.shell, "/bin/zsh");
}

/// 편집은 고른 테마의 id만 바꾼다. 색은 호출자가 넣는다.
#[test]
fn a_first_run_commit_changes_only_the_id_of_the_theme() {
    let mut owner = FakeOwner {
        latest: base(),
        ..FakeOwner::default()
    };
    let mut wizard = SetupWizard::new(WizardOrigin::FirstRun, base());
    wizard.edit(SetupEdit::Theme("Other".to_owned())).unwrap();
    wizard.commit(&mut owner, |_| {}).unwrap();
    let mut expected = base();
    expected.appearance.theme = "Other".to_owned();
    assert_eq!(
        format!("{:?}", owner.submitted[0].appearance),
        format!("{:?}", expected.appearance)
    );
}

/// 연 때의 값으로 되돌린 필드는 편집에서 빠져 다른 저장이 바꾼 값을 덮지 않는다.
#[test]
fn an_edit_back_to_the_opening_value_is_not_an_edit() {
    let (mut wizard, mut owner) = reopened();
    wizard.edit(SetupEdit::Theme("Other".to_owned())).unwrap();
    wizard.edit(SetupEdit::Theme("Base".to_owned())).unwrap();
    owner.latest.appearance.theme = "ChangedElsewhere".to_owned();
    wizard.commit(&mut owner, |_| {}).unwrap();
    assert_eq!(owner.submitted[0].appearance.theme, "ChangedElsewhere");
}

#[test]
fn plugin_setting_edits_reach_the_saved_settings() {
    let (mut wizard, mut owner) = reopened();
    wizard
        .edit(SetupEdit::PluginSetting {
            plugin_id: "p".to_owned(),
            key: "auto".to_owned(),
            value: PluginSettingValue::Bool(true),
        })
        .unwrap();
    wizard.commit(&mut owner, |_| {}).unwrap();
    assert_eq!(
        owner.submitted[0].plugin_settings["p"]["auto"],
        PluginSettingValue::Bool(true)
    );
}

/// 건너뛰기는 그 단계의 편집만 버린다.
#[test]
fn skip_drops_only_the_current_step_edits() {
    let (mut wizard, mut owner) = reopened();
    wizard.edit(SetupEdit::Language("ko".to_owned())).unwrap();
    wizard.next();
    wizard.edit(SetupEdit::Theme("Other".to_owned())).unwrap();
    wizard.edit(SetupEdit::FontSize(20.0)).unwrap();
    wizard.skip();
    assert_eq!(wizard.step(), SetupStep::Keybindings);
    let keys = KeybindingSettings {
        new_tab: vec!["Ctrl+Alt+T".to_owned()],
        ..KeybindingSettings::default()
    };
    wizard
        .edit(SetupEdit::Keybindings(Box::new(keys.clone())))
        .unwrap();
    wizard.commit(&mut owner, |_| {}).unwrap();
    let saved = &owner.submitted[0];
    assert_eq!(saved.general.language, "ko");
    assert_eq!(saved.appearance.theme, "Base");
    assert_eq!(
        saved.appearance.default_font.font_size,
        base().appearance.default_font.font_size
    );
    assert_eq!(saved.keybindings, keys);
}

/// 런타임 검사에 실패하면 저장하지 않고 단계에 머문다.
#[test]
fn an_invalid_merge_is_not_submitted() {
    let (mut wizard, mut owner) = reopened();
    owner.latest.task_pipeline.report_append_bytes = 0;
    wizard.next();
    wizard
        .edit(SetupEdit::FontFamily("Mono".to_owned()))
        .unwrap();
    let err = wizard.commit(&mut owner, |_| {}).unwrap_err();
    assert!(matches!(err, CommitError::Invalid(_)), "{err:?}");
    assert!(owner.submitted.is_empty());
    assert!(!wizard.is_pending());
    assert_eq!(wizard.step(), SetupStep::Appearance);
}

/// V-f3d: 접수 거절은 성공이 아니며 다시 완료할 수 있다.
#[test]
fn a_rejected_submission_leaves_the_wizard_idle() {
    let (mut wizard, mut owner) = reopened();
    owner.reject = Some("writer closed".to_owned());
    assert_eq!(
        wizard.commit(&mut owner, |_| {}),
        Err(CommitError::Rejected("writer closed".to_owned()))
    );
    assert!(!wizard.is_pending());
    owner.reject = None;
    assert!(wizard.commit(&mut owner, |_| {}).is_ok());
}

/// V-f3e: 결과를 기다리는 동안 두 번째 완료와 편집은 받지 않는다.
#[test]
fn a_pending_commit_refuses_a_second_commit_and_edits() {
    let (mut wizard, mut owner) = reopened();
    wizard.commit(&mut owner, |_| {}).unwrap();
    assert_eq!(wizard.commit(&mut owner, |_| {}), Err(CommitError::Busy));
    assert_eq!(
        wizard.edit(SetupEdit::Theme("Other".to_owned())),
        Err(CommitError::Busy)
    );
    assert_eq!(owner.submitted.len(), 1);
}

#[test]
fn a_replaced_file_commits_the_submitted_value_and_reaches_done() {
    let (mut wizard, mut owner) = reopened();
    wizard.edit(SetupEdit::Theme("Other".to_owned())).unwrap();
    let ticket = wizard.commit(&mut owner, |_| {}).unwrap();
    let CommitOutcome::Committed(settings) =
        wizard.on_commit_result(ticket, WizardSaveResult::Replaced)
    else {
        panic!("expected a committed outcome");
    };
    assert_eq!(settings.appearance.theme, "Other");
    assert_eq!(wizard.step(), SetupStep::Done);
    assert!(!wizard.is_pending());
}

/// V-f3: 저장 실패는 단계를 바꾸지 않고 다시 완료할 수 있게 한다.
#[test]
fn a_failed_save_keeps_the_step_and_allows_another_commit() {
    let (mut wizard, mut owner) = reopened();
    wizard.next();
    let ticket = wizard.commit(&mut owner, |_| {}).unwrap();
    let outcome = wizard.on_commit_result(ticket, WizardSaveResult::Failed("disk".to_owned()));
    assert!(matches!(outcome, CommitOutcome::Failed(reason) if reason == "disk"));
    assert_eq!(wizard.step(), SetupStep::Appearance);
    assert!(wizard.commit(&mut owner, |_| {}).is_ok());
}

/// V-f3f: 대체된 요청을 성공으로 접지 않는다.
#[test]
fn a_superseded_save_is_not_a_success() {
    let (mut wizard, mut owner) = reopened();
    let ticket = wizard.commit(&mut owner, |_| {}).unwrap();
    let outcome = wizard.on_commit_result(ticket, WizardSaveResult::Superseded);
    assert!(matches!(outcome, CommitOutcome::Failed(_)), "{outcome:?}");
    assert_ne!(wizard.step(), SetupStep::Done);
}

#[test]
fn a_result_for_another_ticket_is_stale() {
    let (mut wizard, mut owner) = reopened();
    let first = wizard.commit(&mut owner, |_| {}).unwrap();
    assert!(matches!(
        wizard.on_commit_result(first, WizardSaveResult::Failed("x".to_owned())),
        CommitOutcome::Failed(_)
    ));
    let second = wizard.commit(&mut owner, |_| {}).unwrap();
    assert!(matches!(
        wizard.on_commit_result(first, WizardSaveResult::Replaced),
        CommitOutcome::Stale
    ));
    assert!(wizard.is_pending());
    assert!(matches!(
        wizard.on_commit_result(second, WizardSaveResult::Replaced),
        CommitOutcome::Committed(_)
    ));
}

/// 결과를 기다리는 중 취소해도 저장은 멈추지 않는다. 결과가 오면 넣은 값으로 확정한다.
#[test]
fn cancel_while_pending_hands_back_the_ticket() {
    let (mut wizard, mut owner) = reopened();
    wizard.edit(SetupEdit::Theme("Other".to_owned())).unwrap();
    let ticket = wizard.commit(&mut owner, |_| {}).unwrap();
    assert_eq!(wizard.cancel().pending, Some(ticket));
    let CommitOutcome::Committed(settings) =
        wizard.on_commit_result(ticket, WizardSaveResult::Replaced)
    else {
        panic!("expected a committed outcome");
    };
    assert_eq!(settings.appearance.theme, "Other");
}
