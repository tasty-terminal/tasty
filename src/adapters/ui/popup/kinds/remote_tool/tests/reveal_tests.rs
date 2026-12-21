//! Delayed receipt regressions drive the production state accessors and result collector.
use super::receipts::accept;
use super::*;
use crate::adapters::ui::popup::PopupPayload;
fn open(ctx: &egui::Context, slot: &mut PopupPayload) -> FileRequest {
    let mut state = read_ui(slot);
    state.passkey_view = Sub::Form;
    state.kform = PasskeyForm {
        name: "owned".into(),
        kind: "inline".into(),
        editing_original: Some("owned".into()),
        ..Default::default()
    };
    write_ui(slot, state);
    let state = read_ui(slot);
    enqueue(
        ctx,
        &state,
        FileAction::Reveal {
            key: Passkey {
                name: "owned".into(),
                kind: "inline".into(),
                path: "owned-private-file".into(),
            },
            editing: true,
        },
    );
    take_file_requests(ctx).pop().unwrap()
}
fn type_then_clear(slot: &mut PopupPayload) {
    let mut state = read_ui(slot);
    state.kform.value = "replacement draft".into();
    write_ui(slot, state);
    let mut state = read_ui(slot);
    state.kform.value.clear();
    write_ui(slot, state);
}
fn success(slot: &mut PopupPayload, request: &FileRequest) {
    accept(slot, request, Ok(FileValue::Revealed("OLD-CONTENT".into())));
}
#[test]
fn type_then_clear_refuses_old_reveal() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = open(&ctx, &mut slot);
    type_then_clear(&mut slot);
    success(&mut slot, &request);
    assert!(
        read_ui(&slot).kform.value.is_empty(),
        "old receipt overwrote explicitly cleared draft"
    );
}
#[test]
fn cancel_reopen_refuses_old_but_accepts_own_reveal() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = open(&ctx, &mut slot);
    let mut state = read_ui(&slot);
    state.passkey_view = Sub::List;
    write_ui(&mut slot, state);
    let fresh = open(&ctx, &mut slot);
    success(&mut slot, &request);
    assert!(
        read_ui(&slot).kform.value.is_empty(),
        "cancelled edit filled replacement edit"
    );
    accept(
        &mut slot,
        &fresh,
        Ok(FileValue::Revealed("FRESH-CONTENT".into())),
    );
    assert_eq!(read_ui(&slot).kform.value, "FRESH-CONTENT");
}
#[test]
fn original_read_failure_is_visible_without_replacing_draft() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = open(&ctx, &mut slot);
    accept(
        &mut slot,
        &request,
        Err("could not read credential file: entity not found".into()),
    );
    let state = read_ui(&slot);
    assert_eq!(
        state.kerr.as_deref(),
        Some("could not read credential file: entity not found")
    );
    assert!(state.kform.value.is_empty());
    assert_eq!(state.passkey_view, Sub::Form);
}
#[test]
fn untouched_original_accepts_reveal() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = open(&ctx, &mut slot);
    success(&mut slot, &request);
    assert_eq!(read_ui(&slot).kform.value, "OLD-CONTENT");
}
#[test]
fn nonempty_newer_value_survives_reveal() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = open(&ctx, &mut slot);
    let mut state = read_ui(&slot);
    state.kform.value = "NEW-CONTENT".into();
    write_ui(&mut slot, state);
    success(&mut slot, &request);
    assert_eq!(read_ui(&slot).kform.value, "NEW-CONTENT");
}
#[test]
fn new_popup_refuses_old_success_and_error() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = open(&ctx, &mut slot);
    slot = PopupPayload::None;
    let fresh = open(&ctx, &mut slot);
    success(&mut slot, &request);
    accept(
        &mut slot,
        &request,
        Err("could not read credential file: permission denied".into()),
    );
    assert!(read_ui(&slot).kform.value.is_empty());
    assert!(read_ui(&slot).kerr.is_none());
    success(&mut slot, &fresh);
    assert_eq!(read_ui(&slot).kform.value, "OLD-CONTENT");
}
#[test]
fn changed_draft_refuses_old_read_failure() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = open(&ctx, &mut slot);
    type_then_clear(&mut slot);
    accept(
        &mut slot,
        &request,
        Err("could not read credential file: entity not found".into()),
    );
    assert!(read_ui(&slot).kerr.is_none());
    assert!(read_ui(&slot).kform.value.is_empty());
}

fn list_request(ctx: &egui::Context, slot: &mut PopupPayload) -> FileRequest {
    let mut state = read_ui(slot);
    state.passkey_view = Sub::List;
    state.revealed.insert("owned".into());
    state.reveal_owners.insert("owned".into(), Arc::default());
    write_ui(slot, state);
    let state = read_ui(slot);
    enqueue(
        ctx,
        &state,
        FileAction::Reveal {
            key: Passkey {
                name: "owned".into(),
                kind: "inline".into(),
                path: "owned-private-file".into(),
            },
            editing: false,
        },
    );
    take_file_requests(ctx).pop().unwrap()
}
#[test]
fn active_list_reveal_receives_sanitized_failure() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = list_request(&ctx, &mut slot);
    accept(
        &mut slot,
        &request,
        Err("could not read credential file: entity not found".into()),
    );
    assert_eq!(
        read_ui(&slot).kerr.as_deref(),
        Some("could not read credential file: entity not found")
    );
    assert!(read_ui(&slot).revealed_values.is_empty());
}
#[test]
fn reactivated_list_refuses_old_error_but_accepts_current_receipt() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = list_request(&ctx, &mut slot);
    let mut state = read_ui(&slot);
    state.revealed.remove("owned");
    state.reveal_owners.remove("owned");
    write_ui(&mut slot, state);
    let fresh = list_request(&ctx, &mut slot);
    accept(
        &mut slot,
        &request,
        Err("could not read credential file: permission denied".into()),
    );
    assert!(read_ui(&slot).kerr.is_none());
    success(&mut slot, &fresh);
    assert_eq!(read_ui(&slot).revealed_values["owned"].1, "OLD-CONTENT");
}
#[test]
fn retired_list_failure_cannot_appear_in_an_edit_or_returned_list() {
    let ctx = tasty_egui_theme::new_context();
    let mut slot = PopupPayload::None;
    let request = list_request(&ctx, &mut slot);
    let _fresh = open(&ctx, &mut slot);
    let mut state = read_ui(&slot);
    state.passkey_view = Sub::List;
    write_ui(&mut slot, state);
    accept(
        &mut slot,
        &request,
        Err("could not read credential file: entity not found".into()),
    );
    assert!(read_ui(&slot).kerr.is_none());
}
