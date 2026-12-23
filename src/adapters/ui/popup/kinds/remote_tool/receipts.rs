//! File results update only their original popup; pending ownership outlives retired Views.
use super::*;

const FILE_REQUESTS: &str = "remote_tool.file_requests";
pub(super) fn enqueue(ctx: &egui::Context, state: &UiState, action: FileAction) {
    ctx.memory_mut(|memory| {
        let queue = memory
            .data
            .get_temp_mut_or_default::<Vec<FileRequest>>(egui::Id::unique(FILE_REQUESTS));
        if queue.len() >= 64 {
            tracing::warn!("remote tool request capacity exhausted");
            return;
        }
        queue.push(FileRequest {
            popup: Arc::downgrade(&state.identity),
            view: state.view.clone(),
            owner: reveal::capture(state, &action),
            action,
            _pending: PendingToken::admit(state.pending.clone()),
        });
    });
}
pub(crate) fn take_file_requests(ctx: &egui::Context) -> Vec<FileRequest> {
    ctx.memory_mut(|memory| {
        std::mem::take(
            memory
                .data
                .get_temp_mut_or_default::<Vec<FileRequest>>(egui::Id::unique(FILE_REQUESTS)),
        )
    })
}
pub(crate) fn accept_file_result(
    view: &mut MainViewState,
    request: &FileRequest,
    result: Result<FileValue, String>,
) -> bool {
    let Some(popup) = view
        .popups
        .entries_of_mut(REMOTE_TOOL_POPUP_ID)
        .find(|popup| asked_by(&popup.payload, request))
    else {
        return false;
    };
    settle(&mut popup.payload, request, result);
    true
}

/// 결과를 요청한 팝업이 이 데이터를 가진 팝업인지.
fn asked_by(payload: &super::super::super::PopupPayload, request: &FileRequest) -> bool {
    matches!(payload, super::super::super::PopupPayload::RemoteTool(ui)
        if request.popup.ptr_eq(&Arc::downgrade(&ui.identity)))
}

/// `value`가 패스키 값이라 창보다 오래 두면 안 되는지. 종류가 path이면 값은 파일 경로다.
/// 종류를 바꿔도 칸의 글자는 남으므로, 한 번 패스키 값이 된 글자는 비울 때까지 그대로 본다.
pub(super) fn holds_secret(form: &PasskeyForm, before: bool) -> bool {
    !form.value.is_empty() && (before || form.kind != "path")
}

/// 창을 없애기 전에 패스키 값을 지운다. 이름·종류와 다른 양식은 남긴다. 보이던 값은 다시 가리고, 아직 오지 않은
/// 패스키 값의 조회 결과는 받지 않는다. 편집하던 `path`의 파일 경로는 받는다.
///
/// `pending`은 App이 결과를 기다리는 요청 전부이고, 그중 `view`가 낸 패스키 저장만 본다(저장할 값은 저장 명령이 따로
/// 가지므로 저장은 끝까지 진행된다). 열린 양식과 편집도 내용도 같은 요청은 양식의 값을 지울 때 사본의 값도 함께 지워,
/// 저장 결과를 그 양식이 받게 한다. 나머지는 종류와 관계없이 값을 지우고, 값이 빈 양식과 내용이 같아져도 결과가
/// 들어가지 않도록 편집 표지를 없앤다.
pub(crate) fn forget_secrets<'a>(
    view: &mut MainViewState,
    pending: impl Iterator<Item = &'a mut FileRequest>,
) {
    // 닫힌 팝업은 되살리지 않으므로 값이 든 데이터를 통째로 버린다.
    view.popups.discard_closed_payloads(REMOTE_TOOL_POPUP_ID);
    let mut saves: Vec<_> = pending
        .filter(|request| request.view.ptr_eq(&view.webview_identity))
        .filter(|request| matches!(request.action, FileAction::SavePasskey(_)))
        .collect();
    for popup in view.popups.entries_of_mut(REMOTE_TOOL_POPUP_ID) {
        let super::super::super::PopupPayload::RemoteTool(ui) = &mut popup.payload else {
            continue;
        };
        if ui.kform.kind != "path" {
            ui.key_edit.store(true, Ordering::Relaxed);
        }
        for (_, owner) in ui.reveal_owners.drain() {
            owner.store(true, Ordering::Relaxed);
        }
        ui.revealed.clear();
        ui.revealed_values.clear();
        let secret = holds_secret(&ui.kform, ui.kform_secret);
        saves.retain_mut(|request| {
            let current = request.popup.ptr_eq(&Arc::downgrade(&ui.identity))
                && reveal::saved_by(request, &ui.key_edit)
                && matches!(&request.action, FileAction::SavePasskey(form) if *form == ui.kform);
            if current && secret {
                forget_saved_value(request);
            }
            !current
        });
        if secret {
            ui.kform.value.clear();
            ui.kform_secret = false;
        }
    }
    for request in saves {
        forget_saved_value(request);
        request.owner = None;
    }
}

fn forget_saved_value(request: &mut FileRequest) {
    if let FileAction::SavePasskey(form) = &mut request.action {
        form.value.clear();
    }
}

fn settle(
    payload: &mut super::super::super::PopupPayload,
    request: &FileRequest,
    result: Result<FileValue, String>,
) {
    let mut state = read_ui(payload);
    state.files.reread();
    match (&request.action, result) {
        (FileAction::SaveProfile(form), result)
            if form == &state.pform && reveal::saved_by(request, &state.profile_edit) =>
        {
            match result {
                Ok(value) => {
                    state.perr = None;
                    state.profile_view = Sub::List;
                    if let FileValue::Detection(id, name) = value {
                        state.detecting = Some(DetectJob { id, name });
                    }
                }
                Err(error) => state.perr = Some(error),
            }
        }
        (FileAction::SaveAttach(form), result)
            if form == &state.aform && reveal::saved_by(request, &state.attach_edit) =>
        {
            match result {
                Ok(_) => {
                    state.aerr = None;
                    state.attach_view = Sub::List;
                }
                Err(error) => state.aerr = Some(error),
            }
        }
        (FileAction::SavePasskey(form), result)
            if form == &state.kform && reveal::saved_by(request, &state.key_edit) =>
        {
            match result {
                Ok(_) => {
                    state.kerr = None;
                    state.passkey_view = Sub::List;
                    state.revealed.clear();
                    state.revealed_values.clear();
                }
                Err(error) => state.kerr = Some(error),
            }
        }
        (FileAction::Detect(_), Ok(FileValue::Detection(id, name))) => {
            state.detecting = Some(DetectJob { id, name })
        }
        (FileAction::Reveal { key, editing }, result) => {
            reveal::settle(&mut state, request, key, *editing, result)
        }
        (FileAction::DeleteProfile(name), result) => delete_profile(&mut state, name, result),
        (FileAction::DeletePasskey(name), result)
            if state.passkey_view == Sub::ConfirmDelete(name.clone()) =>
        {
            match result {
                Ok(_) => {
                    state.passkey_view = Sub::List;
                    state.kerr = None;
                }
                Err(error) => state.kerr = Some(error),
            }
        }
        (_, Err(error)) => tracing::warn!(%error,"remote tool request failed"),
        _ => {}
    }
    write_ui(payload, state);
}

fn delete_profile(state: &mut UiState, name: &str, result: Result<FileValue, String>) {
    let mut observed = false;
    for (view, error) in [
        (&mut state.profile_view, &mut state.perr),
        (&mut state.attach_view, &mut state.aerr),
    ] {
        if *view == Sub::ConfirmDelete(name.to_owned()) {
            observed = true;
            match &result {
                Ok(_) => {
                    *view = Sub::List;
                    *error = None;
                }
                Err(message) => *error = Some(message.clone()),
            }
        }
    }
    if !observed && let Err(error) = result {
        tracing::warn!(%error,"remote profile deletion failed after its confirmation changed");
    }
}

/// 시험용: 원격 도구의 프로필 양식을 `name`으로 채워 열고 저장을 요청한다.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn save_profile_for_test(ctx: &egui::Context, view: &mut MainViewState, name: &str) {
    for def in super::super::super::defs::all_defs() {
        view.popups.register_def(def, 1.0);
    }
    let request = crate::intent::OpenRequest::new(
        REMOTE_TOOL_POPUP_ID,
        tasty_model::popup_kind::PopupScope::Window,
    );
    // intent-exempt: 시험 전용 도우미
    let iid = view.popups.open_request(&request, true).expect("opens");
    let ui = UiState {
        view: view.webview_identity.clone(),
        profile_view: Sub::Form,
        pform: ProfileForm {
            kind: "http".into(),
            name: name.into(),
            ..Default::default()
        },
        ..Default::default()
    };
    enqueue(ctx, &ui, FileAction::SaveProfile(ui.pform.clone()));
    write_ui(
        &mut view.popups.instance_mut(iid).expect("open").payload,
        ui,
    );
}

/// 시험용: 프로필 양식을 보고 있으면 그 이름.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn profile_form_for_test(view: &MainViewState) -> Option<String> {
    let ui = read_ui(view.popups.topmost_payload(REMOTE_TOOL_POPUP_ID)?);
    (ui.profile_view == Sub::Form).then_some(ui.pform.name)
}

/// 시험용: 팝업 데이터 하나에 결과를 넘긴다.
#[cfg(test)]
pub(super) fn accept(
    payload: &mut super::super::super::PopupPayload,
    request: &FileRequest,
    result: Result<FileValue, String>,
) -> bool {
    let asked = asked_by(payload, request);
    if asked {
        settle(payload, request, result);
    }
    asked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::ui::popup::PopupPayload;
    #[test]
    fn pending_form_keeps_failure_draft_until_final_request_owner_releases_it() {
        let ctx = tasty_egui_theme::new_context();
        let mut slot = PopupPayload::None;
        let state = UiState {
            profile_view: Sub::Form,
            pform: ProfileForm {
                name: "draft".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        write_ui(&mut slot, state.clone());
        enqueue(&ctx, &state, FileAction::SaveProfile(state.pform.clone()));
        let request = take_file_requests(&ctx).pop().unwrap();
        let retained = request.clone();
        assert_eq!(state.pending.load(Ordering::Relaxed), 1);
        assert!(accept(&mut slot, &request, Err("storage refused".into())));
        let current = read_ui(&slot);
        assert_eq!(current.pform, state.pform);
        assert_eq!(current.profile_view, Sub::Form);
        assert_eq!(current.perr.as_deref(), Some("storage refused"));
        drop(request);
        assert_eq!(state.pending.load(Ordering::Relaxed), 1);
        drop(retained);
        assert_eq!(state.pending.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn newer_form_edits_survive_an_older_success_receipt() {
        let ctx = tasty_egui_theme::new_context();
        let mut slot = PopupPayload::None;
        let state = UiState {
            profile_view: Sub::Form,
            ..Default::default()
        };
        enqueue(&ctx, &state, FileAction::SaveProfile(state.pform.clone()));
        let request = take_file_requests(&ctx).pop().unwrap();
        let mut current = state.clone();
        current.pform.name = "newer edit".into();
        write_ui(&mut slot, current.clone());
        assert!(accept(&mut slot, &request, Ok(FileValue::Saved)));
        assert_eq!(read_ui(&slot).pform, current.pform);
        assert_eq!(read_ui(&slot).profile_view, Sub::Form);
    }
    #[test]
    fn retired_popup_receipt_cannot_change_a_new_observer() {
        let ctx = tasty_egui_theme::new_context();
        let mut slot = PopupPayload::None;
        let original = UiState::default();
        enqueue(
            &ctx,
            &original,
            FileAction::SaveProfile(original.pform.clone()),
        );
        let request = take_file_requests(&ctx).pop().unwrap();
        let next = UiState {
            profile_view: Sub::Form,
            ..Default::default()
        };
        write_ui(&mut slot, next.clone());
        assert!(!accept(&mut slot, &request, Ok(FileValue::Saved)));
        assert_eq!(read_ui(&slot).profile_view, Sub::Form);
        assert!(Arc::ptr_eq(&read_ui(&slot).identity, &next.identity));
        drop(request);
        assert_eq!(original.pending.load(Ordering::Relaxed), 0);
        assert_eq!(next.pending.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn delete_stays_in_confirmation_on_failure_and_leaves_only_after_success() {
        let ctx = tasty_egui_theme::new_context();
        let mut slot = PopupPayload::None;
        let state = UiState {
            passkey_view: Sub::ConfirmDelete("owned".into()),
            ..Default::default()
        };
        write_ui(&mut slot, state.clone());
        enqueue(&ctx, &state, FileAction::DeletePasskey("owned".into()));
        let request = take_file_requests(&ctx).pop().unwrap();
        assert!(accept(&mut slot, &request, Err("cleanup failed".into())));
        assert_eq!(read_ui(&slot).passkey_view, state.passkey_view);
        assert_eq!(read_ui(&slot).kerr.as_deref(), Some("cleanup failed"));
        drop(request);
        let current = read_ui(&slot);
        enqueue(&ctx, &current, FileAction::DeletePasskey("owned".into()));
        let retry = take_file_requests(&ctx).pop().unwrap();
        assert!(accept(&mut slot, &retry, Ok(FileValue::Saved)));
        assert_eq!(read_ui(&slot).passkey_view, Sub::List);
        assert!(read_ui(&slot).kerr.is_none());
    }
    /// 양식 하나를 연 창 상태와, 그 양식이 낸 요청.
    fn asked(form: PasskeyForm, action: FileAction) -> (MainViewState, FileRequest) {
        let (mut view, _session) = crate::state::tests::test_state();
        for def in crate::adapters::ui::popup::defs::all_defs() {
            view.popups.register_def(def, 1.0);
        }
        let iid = view
            .popups
            .open_request(
                &crate::intent::OpenRequest::new(
                    REMOTE_TOOL_POPUP_ID,
                    tasty_model::popup_kind::PopupScope::Window,
                ),
                true,
            )
            .expect("remote_tool opens");
        let ui = UiState {
            tab: Tab::Passkeys,
            passkey_view: Sub::Form,
            kform: form,
            ..Default::default()
        };
        let ctx = tasty_egui_theme::new_context();
        enqueue(&ctx, &ui, action);
        write_ui(&mut view.popups.instance_mut(iid).unwrap().payload, ui);
        (view, take_file_requests(&ctx).pop().unwrap())
    }
    fn shown(view: &MainViewState) -> UiState {
        read_ui(view.popups.topmost_payload(REMOTE_TOOL_POPUP_ID).unwrap())
    }
    fn key_form(kind: &str, value: &str) -> PasskeyForm {
        PasskeyForm {
            name: "owned".into(),
            kind: kind.into(),
            value: value.into(),
            ..Default::default()
        }
    }
    /// 창을 없애기 전에 패스키 값은 지우고 이름과 종류는 남긴다. 기다리던 저장이 끝나면 그 결과를 그대로 받는다.
    #[test]
    fn a_passkey_value_is_dropped_and_its_pending_save_still_settles() {
        let form = key_form("inline", "private-fixture");
        let (mut view, mut request) = asked(form.clone(), FileAction::SavePasskey(form));
        forget_secrets(&mut view, std::iter::once(&mut request));
        let ui = shown(&view);
        assert!(ui.kform == key_form("inline", ""), "값만 지운다");
        assert_eq!(ui.passkey_view, Sub::Form);
        assert!(matches!(&request.action, FileAction::SavePasskey(f) if f.value.is_empty()));
        assert!(accept_file_result(
            &mut view,
            &request,
            Ok(FileValue::Saved)
        ));
        assert_eq!(shown(&view).passkey_view, Sub::List);
    }
    /// 닫혔지만 닫기 큐에 남은 팝업의 값도 창을 없애기 전에 버린다. 닫힘 기록은 남는다.
    #[test]
    fn a_closed_popup_waiting_for_its_hook_loses_its_passkey_value() {
        let form = key_form("inline", "private-fixture");
        let (mut view, _request) = asked(form.clone(), FileAction::SavePasskey(form));
        // intent-exempt: 닫기 큐를 만드는 시험
        view.popups.close(REMOTE_TOOL_POPUP_ID);
        forget_secrets(&mut view, std::iter::empty());
        let closed = view.popups.take_closed_queue();
        assert_eq!(closed.len(), 1);
        assert!(matches!(closed[0].payload, PopupPayload::None));
    }
    fn saved_value(request: &FileRequest) -> &str {
        match &request.action {
            FileAction::SavePasskey(form) => &form.value,
            _ => panic!("not a passkey save"),
        }
    }
    /// 저장한 뒤 양식을 고치고 창을 없애면 저장 사본의 값도 지운다. 두 값이 모두 비어 내용이 같아져도 고친 양식은
    /// 앞 저장의 결과를 받지 않는다.
    #[test]
    fn a_save_whose_form_changed_is_forgotten_before_parking() {
        for result in [Ok(()), Err("storage refused".to_owned())] {
            let form = key_form("inline", "private-fixture");
            let (mut view, mut request) = asked(form.clone(), FileAction::SavePasskey(form));
            let popup = view.popups.entries_of_mut(REMOTE_TOOL_POPUP_ID).next();
            let payload = &mut popup.unwrap().payload;
            let mut ui = read_ui(payload);
            ui.kform.value = "newer-fixture".into();
            write_ui(payload, ui);
            forget_secrets(&mut view, std::iter::once(&mut request));
            assert_eq!(saved_value(&request), "");
            accept_file_result(&mut view, &request, result.map(|()| FileValue::Saved));
            let ui = shown(&view);
            assert_eq!(ui.passkey_view, Sub::Form);
            assert!(ui.kerr.is_none());
            assert!(ui.kform == key_form("inline", ""));
        }
    }
    /// 저장한 뒤 팝업을 닫고 창을 없애면 저장 사본의 값은 종류와 관계없이 지운다.
    #[test]
    fn a_save_whose_popup_closed_is_forgotten_before_parking() {
        for kind in ["inline", "path"] {
            let form = key_form(kind, "private-fixture");
            let (mut view, mut request) = asked(form.clone(), FileAction::SavePasskey(form));
            // intent-exempt: 닫힌 팝업을 만드는 시험
            view.popups.close(REMOTE_TOOL_POPUP_ID);
            forget_secrets(&mut view, std::iter::once(&mut request));
            assert_eq!(saved_value(&request), "", "{kind}");
        }
    }
    /// 다른 창 상태가 낸 저장은 값도 편집 표지도 그대로다.
    #[test]
    fn parking_leaves_the_saves_of_another_window_alone() {
        let form = key_form("inline", "private-fixture");
        let (_other_view, mut request) = asked(form.clone(), FileAction::SavePasskey(form.clone()));
        let other = Arc::new(());
        request.view = Arc::downgrade(&other);
        let (mut view, _request) = asked(form.clone(), FileAction::SavePasskey(form));
        forget_secrets(&mut view, std::iter::once(&mut request));
        assert_eq!(saved_value(&request), "private-fixture");
        assert!(request.owner.is_some());
    }
    /// 저장을 낸 편집을 취소하고 같은 내용으로 다시 연 양식은 앞 저장의 성공도 실패도 받지 않는다.
    #[test]
    fn a_reopened_edit_ignores_the_receipt_of_the_save_before_it() {
        type Edit = (FileAction, fn(&mut UiState), fn(&UiState) -> (&Sub, bool));
        let edits: [Edit; 3] = [
            (
                FileAction::SavePasskey(key_form("inline", "")),
                |ui| {
                    reveal::begin_form(ui);
                    ui.kform = key_form("inline", "");
                    ui.passkey_view = Sub::Form;
                },
                |ui| (&ui.passkey_view, ui.kerr.is_some()),
            ),
            (
                FileAction::SaveProfile(import_prefill("owned")),
                |ui| ui.open_profile_form(import_prefill("owned")),
                |ui| (&ui.profile_view, ui.perr.is_some()),
            ),
            (
                FileAction::SaveAttach(AttachForm::default()),
                |ui| ui.open_attach_form(AttachForm::default()),
                |ui| (&ui.attach_view, ui.aerr.is_some()),
            ),
        ];
        for (action, open, shown) in edits {
            for same_edit in [true, false] {
                for result in [Ok(()), Err("storage refused".to_owned())] {
                    let ctx = tasty_egui_theme::new_context();
                    let mut ui = UiState::default();
                    open(&mut ui);
                    enqueue(&ctx, &ui, action.clone());
                    let request = take_file_requests(&ctx).pop().unwrap();
                    let mut slot = PopupPayload::None;
                    write_ui(&mut slot, ui.clone());
                    if !same_edit {
                        for view in [
                            &mut ui.passkey_view,
                            &mut ui.profile_view,
                            &mut ui.attach_view,
                        ] {
                            *view = Sub::List;
                        }
                        write_ui(&mut slot, ui.clone());
                        open(&mut ui);
                        write_ui(&mut slot, ui);
                    }
                    let failed = result.is_err();
                    accept(&mut slot, &request, result.map(|()| FileValue::Saved));
                    let after = read_ui(&slot);
                    let (view, error) = shown(&after);
                    assert_eq!(*view == Sub::List, same_edit && !failed);
                    assert_eq!(error, same_edit && failed);
                }
            }
        }
    }
    /// 저장한 뒤 창을 없앴다가 다시 열고, 편집을 취소하고 같은 패스키를 다시 편집하면 앞 저장의 응답이 새 양식을
    /// 건드리지 않는다. 창을 없앨 때 저장 사본의 값도 비워져 내용만으로는 새 양식과 구별되지 않는다.
    #[test]
    fn a_save_before_parking_does_not_settle_a_later_edit_of_the_same_passkey() {
        for result in [Ok(()), Err("storage refused".to_owned())] {
            let form = key_form("inline", "private-fixture");
            let (mut view, mut request) = asked(form.clone(), FileAction::SavePasskey(form));
            forget_secrets(&mut view, std::iter::once(&mut request));
            for reopen in [false, true] {
                let popup = view.popups.entries_of_mut(REMOTE_TOOL_POPUP_ID).next();
                let payload = &mut popup.unwrap().payload;
                let mut ui = read_ui(payload);
                ui.passkey_view = Sub::List;
                if reopen {
                    reveal::begin_form(&mut ui);
                    ui.kform = key_form("inline", "");
                    ui.passkey_view = Sub::Form;
                }
                write_ui(payload, ui);
            }
            assert!(
                matches!(&request.action, FileAction::SavePasskey(f) if *f == shown(&view).kform)
            );
            accept_file_result(&mut view, &request, result.map(|()| FileValue::Saved));
            assert_eq!(shown(&view).passkey_view, Sub::Form);
            assert!(shown(&view).kerr.is_none());
        }
    }
    /// 종류가 path이면 값은 파일 경로라 남긴다. inline 값을 친 뒤 종류만 바꾼 글자는 지운다.
    #[test]
    fn a_path_is_kept_but_a_value_typed_before_the_kind_changed_is_not() {
        let form = key_form("path", "~/.ssh/id");
        let (mut view, _request) = asked(form.clone(), FileAction::SavePasskey(form));
        forget_secrets(&mut view, std::iter::empty());
        assert_eq!(shown(&view).kform.value, "~/.ssh/id");
        let popup = view.popups.entries_of_mut(REMOTE_TOOL_POPUP_ID).next();
        let payload = &mut popup.unwrap().payload;
        let mut ui = read_ui(payload);
        ui.kform_secret = true;
        write_ui(payload, ui);
        forget_secrets(&mut view, std::iter::empty());
        assert!(shown(&view).kform.value.is_empty());
    }
    /// 목록에서 보던 값은 가리고, 창을 없앤 뒤 도착한 조회 결과는 어느 칸에도 넣지 않는다.
    #[test]
    fn revealed_values_are_hidden_and_a_late_reveal_is_refused() {
        let key = Passkey {
            name: "owned".into(),
            kind: "inline".into(),
            path: "owned-file".into(),
        };
        let mut form = key_form("inline", "");
        form.editing_original = Some("owned".into());
        let (mut view, request) = asked(
            form,
            FileAction::Reveal {
                key: key.clone(),
                editing: true,
            },
        );
        let popup = view.popups.entries_of_mut(REMOTE_TOOL_POPUP_ID).next();
        let payload = &mut popup.unwrap().payload;
        let mut ui = read_ui(payload);
        ui.revealed.insert("owned".into());
        ui.revealed_values
            .insert("owned".into(), (key, "private-fixture".into()));
        write_ui(payload, ui);
        forget_secrets(&mut view, std::iter::empty());
        assert!(shown(&view).revealed.is_empty());
        assert!(shown(&view).revealed_values.is_empty());
        accept_file_result(
            &mut view,
            &request,
            Ok(FileValue::Revealed("private-fixture".into())),
        );
        assert!(shown(&view).kform.value.is_empty());
    }
    #[test]
    fn late_reveal_does_not_fill_a_new_credential_kind() {
        let ctx = tasty_egui_theme::new_context();
        let mut slot = PopupPayload::None;
        let original = UiState {
            passkey_view: Sub::Form,
            kform: PasskeyForm {
                editing_original: Some("owned".into()),
                kind: "path".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let key = Passkey {
            name: "owned".into(),
            kind: "path".into(),
            path: "owned-old-reference".into(),
        };
        enqueue(&ctx, &original, FileAction::Reveal { key, editing: true });
        let request = take_file_requests(&ctx).pop().unwrap();
        let mut current = original;
        current.kform.kind = "inline".into();
        write_ui(&mut slot, current);
        assert!(accept(
            &mut slot,
            &request,
            Ok(FileValue::Revealed("owned-old-reference".into()))
        ));
        assert!(read_ui(&slot).kform.value.is_empty());
        assert_eq!(read_ui(&slot).kform.kind, "inline");
    }
}
