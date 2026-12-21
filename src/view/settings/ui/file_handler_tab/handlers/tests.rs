use super::*;
use crate::app::settings::settings_edit::apply_registry_edit;
use std::sync::Arc;

type Reg = Arc<tasty_file_handler::FileHandlerRegistry>;

/// host `html-system`(50) · `directory-system`(50)을 가진 registry.
fn registry() -> (Reg, FileHandlerRegistry) {
    let reg: Reg = Arc::new(tasty_file_handler::FileHandlerRegistry::new());
    reg.install_host_defaults(
        "[[handler]]\nid = \"html-system\"\ndetector = \"html\"\npriority = 50\n\
         [handler.action]\nkind = \"system\"\n\
         [[handler]]\nid = \"directory-system\"\ndetector = \"$directory\"\npriority = 50\n\
         [handler.action]\nkind = \"system\"\n",
    );
    let catalog = FileHandlerRegistry::new(reg.clone());
    (reg, catalog)
}

fn commit(fh: &mut FileHandlerEditDraft, catalog: &FileHandlerRegistry) {
    let r = handler_rows(catalog, fh);
    commit_handler(fh, &r);
}

fn form(short: &str, detector: Option<&str>) -> AddHandlerForm {
    AddHandlerForm {
        open: true,
        short_name_input: short.into(),
        detector: detector.map(Into::into),
        action_kind: AddHandlerActionKind::System,
        ..AddHandlerForm::default()
    }
}

fn save(reg: &Reg, fh: FileHandlerEditDraft) {
    let format = tasty_file_format::FileFormatRegistry::new();
    for edit in fh.into_edits() {
        apply_registry_edit(&format, reg, crate::hook_handler::global(), edit);
    }
}

#[test]
fn a_new_handler_is_saved_as_user_short_with_default_priority() {
    let (reg, catalog) = registry();
    let mut fh = FileHandlerEditDraft {
        add_handler_form: form("notes-view", Some("html")),
        ..FileHandlerEditDraft::default()
    };
    commit(&mut fh, &catalog);
    assert!(!fh.add_handler_form.open);
    let rows = handler_rows(&catalog, &fh);
    let new = rows
        .iter()
        .find(|r| r.id.as_str() == "user/notes-view")
        .expect("새 행");
    assert_eq!(new.pending, Some(HdlPending::Add));
    assert_eq!(new.priority, 100);
    assert_eq!(row_trailing(new), FhTrailing::Undo);
    save(&reg, fh);
    let h = reg
        .handler(&HandlerId("user/notes-view".into()))
        .expect("저장된 handler");
    assert_eq!(h.priority, 100);
    assert_eq!(h.owner, HandlerOwner::User);
}

#[test]
fn rows_sort_by_priority_then_id_and_host_rows_are_locked() {
    let (_reg, catalog) = registry();
    let mut fh = FileHandlerEditDraft {
        add_handler_form: AddHandlerForm {
            priority_input: "10".into(),
            ..form("zz", Some("html"))
        },
        ..FileHandlerEditDraft::default()
    };
    commit(&mut fh, &catalog);
    let rows = handler_rows(&catalog, &fh);
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        ids,
        ["user/zz", "host/directory-system", "host/html-system"]
    );
    assert_eq!(row_trailing(&rows[1]), FhTrailing::Lock);
}

#[test]
fn the_same_short_name_replaces_the_earlier_user_handler() {
    let (reg, catalog) = registry();
    reg.upsert_user_handler(UserHandlerUpsertDecl {
        open_placement: Default::default(),
        id: "user/v".into(),
        detector: Some("html".into()),
        priority: Some(70),
        display_name_i18n_key: None,
        disabled: None,
        action: Some(UserHandlerActionDecl::System),
    })
    .expect("seed");
    let mut fh = FileHandlerEditDraft {
        add_handler_form: form("v", Some("$directory")),
        ..FileHandlerEditDraft::default()
    };
    let rows = handler_rows(&catalog, &fh);
    let check = check_handler_form(&fh.add_handler_form, &rows);
    assert!(check.exists);
    assert_eq!(check.full_id, "user/v");
    commit_handler(&mut fh, &rows);
    let rows = handler_rows(&catalog, &fh);
    let v = rows.iter().find(|r| r.id.as_str() == "user/v").expect("v");
    assert_eq!(v.pending, Some(HdlPending::Replace));
    assert_eq!(v.detector, "$directory");
    assert_eq!(rows.iter().filter(|r| r.id.as_str() == "user/v").count(), 1);
    undo_handler(&mut fh, v);
    let rows = handler_rows(&catalog, &fh);
    let v = rows.iter().find(|r| r.id.as_str() == "user/v").expect("v");
    assert_eq!((v.pending, v.priority), (None, 70));
}

#[test]
fn field_errors_follow_the_design_rules() {
    let rows = Vec::new();
    let bad = check_handler_form(&form("My_View", Some("html")), &rows);
    assert_eq!(
        bad.err_short,
        Some(t("settings.file_handler.handlers.err_short_chars"))
    );
    let long = check_handler_form(&form(&"a".repeat(33), Some("html")), &rows);
    assert!(long.err_short.is_some());
    let prio = check_handler_form(
        &AddHandlerForm {
            priority_input: "1.5".into(),
            ..form("v", Some("html"))
        },
        &rows,
    );
    assert_eq!(
        prio.err_priority,
        Some(t("settings.file_handler.handlers.err_priority_int"))
    );
    let ipc = |m: &str| {
        check_handler_form(
            &AddHandlerForm {
                action_kind: AddHandlerActionKind::Ipc,
                action_ipc_method: m.into(),
                ..form("v", Some("html"))
            },
            &rows,
        )
    };
    assert!(ipc("open").err_method.is_some());
    assert!(ipc("com..open").err_method.is_some());
    assert_eq!(ipc("com.example.foo.open").err_method, None);
    assert!(!ipc("").can_add, "IPC는 메서드가 있어야 Add가 눌린다");
    assert!(!check_handler_form(&form("v", None), &rows).can_add);
}

/// 카드가 열린 동안 고른 detector가 사라지면 값을 비우고 Add가 막힌다.
#[test]
fn a_vanished_detector_clears_the_selection() {
    let mut f = form("v", Some("gone"));
    forget_vanished_detector(&mut f, &["html".to_string()]);
    assert_eq!(f.detector, None);
    assert!(!check_handler_form(&f, &[]).can_add);
    let mut kept = form("v", Some("html"));
    forget_vanished_detector(&mut kept, &["html".to_string()]);
    assert_eq!(kept.detector.as_deref(), Some("html"));
}

#[test]
fn errors_block_the_commit_and_keep_the_card_open() {
    let (_reg, catalog) = registry();
    let mut fh = FileHandlerEditDraft {
        add_handler_form: AddHandlerForm {
            priority_input: "x".into(),
            ..form("v", Some("html"))
        },
        ..FileHandlerEditDraft::default()
    };
    commit(&mut fh, &catalog);
    assert!(fh.add_handler.is_empty());
    assert!(fh.add_handler_form.open && fh.add_handler_form.tried);
}

/// 같은 priority면 user > plugin > host 순이다. 저장 전 대기 행도 그 자리에 서고, 저장한 뒤
/// `handlers_for`가 돌려주는 실행 순서와 목록 순서가 같다.
#[test]
fn rows_follow_the_run_order_and_match_handlers_for_after_save() {
    use tasty_file_handler::config::{HandlerDecl, PluginHandlerActionDecl};
    let (reg, catalog) = registry();
    reg.install_plugin_handlers(
        "com.example.md",
        &[HandlerDecl::<PluginHandlerActionDecl> {
            id: "preview".into(),
            detector: "html".into(),
            priority: 50,
            display_name_i18n_key: None,
            disabled: false,
            action: PluginHandlerActionDecl::Ipc {
                method: "com.example.md.open".into(),
            },
        }],
    );
    let mut fh = FileHandlerEditDraft {
        add_handler_form: AddHandlerForm {
            priority_input: "50".into(),
            ..form("zz-viewer", Some("html"))
        },
        ..FileHandlerEditDraft::default()
    };
    commit(&mut fh, &catalog);
    let html: Vec<String> = handler_rows(&catalog, &fh)
        .iter()
        .filter(|r| r.detector == "html")
        .map(|r| r.id.as_str().to_string())
        .collect();
    let expected = [
        "user/zz-viewer",
        "com.example.md/preview",
        "host/html-system",
    ];
    assert_eq!(html, expected, "대기 행도 실행 순서의 자리에 선다");
    save(&reg, fh);
    let run: Vec<String> = reg
        .handlers_for(&tasty_file_format::DetectorId("html".into()))
        .iter()
        .map(|h| h.id.as_str().to_string())
        .collect();
    assert_eq!(run, expected);
    let saved: Vec<String> = handler_rows(&catalog, &FileHandlerEditDraft::default())
        .iter()
        .filter(|r| r.detector == "html")
        .map(|r| r.id.as_str().to_string())
        .collect();
    assert_eq!(saved, run, "저장 뒤 목록과 실행 순서가 같다");
}

#[test]
fn placement_draft_preserves_the_plugin_and_other_overrides() {
    use tasty_plugin_protocol::host_port::FileHandlerRegistryPort;
    let (reg, catalog) = registry();
    FileHandlerRegistryPort::install_plugin_handlers(
        reg.as_ref(),
        "com.tasty.markdown",
        &[
            serde_json::json!({"id":"viewer","priority":50,"detector":"markdown","action":{"kind":"open_surface","surface_kind":"markdown","param_key":"file"}}),
        ],
    );
    let id = HandlerId::new("com.tasty.markdown/viewer");
    let mut draft = FileHandlerEditDraft::default();
    draft
        .handler_placement
        .insert(id.clone(), Some(OpenPlacement::SurfaceRight));
    let row = handler_rows(&catalog, &draft)
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    assert!(row.surface && matches!(row.owner, HandlerOwner::Plugin(_)));
    assert_eq!(row.pending, Some(HdlPending::Placement));
    assert_eq!(row_trailing(&row), FhTrailing::Undo);
    let unrelated = HandlerId::new("user/other");
    draft
        .handler_placement
        .insert(unrelated.clone(), Some(OpenPlacement::PaneUp));
    undo_handler(&mut draft, &row);
    assert!(draft.handler_placement.contains_key(&unrelated));
    assert!(!draft.handler_placement.contains_key(&id));
    drop(draft);
    assert!(reg.export_user_config().is_empty());
    let mut draft = FileHandlerEditDraft::default();
    draft
        .handler_placement
        .insert(id.clone(), Some(OpenPlacement::SurfaceRight));
    save(&reg, draft);
    let text = reg.export_user_config();
    assert!(text.contains("surface_right"));
    assert!(
        !text.contains("action") && !text.contains("surface_kind") && !text.contains("param_key")
    );
    reg.replace_user_config_text(&text).unwrap();
    let item = reg.handler(&id).unwrap();
    assert!(
        matches!(item.action, HandlerAction::OpenSurface { surface_kind, param_key } if surface_kind == "markdown" && param_key=="file")
    );
    let row = handler_rows(&catalog, &FileHandlerEditDraft::default())
        .into_iter()
        .find(|r| r.id == id)
        .unwrap();
    assert_eq!(row.placement, Some(OpenPlacement::SurfaceRight));
    assert_eq!(row_trailing(&row), FhTrailing::Lock);
    reg.set_user_handler_disabled(&id, true);
    let mut reset = FileHandlerEditDraft::default();
    reset.handler_placement.insert(id.clone(), None);
    save(&reg, reset);
    let item = reg.handler(&id).unwrap();
    assert!(item.disabled);
    assert_eq!(item.open_placement, OpenPlacement::NewTab);
    assert!(!reg.export_user_config().contains("open_placement"));
}

#[test]
fn only_surface_cards_save_a_destination() {
    let mut card = form("preview", Some("markdown"));
    card.placement = Some(OpenPlacement::PaneLeft);
    card.action_surface_kind = "markdown".into();
    assert_eq!(build_add_handler_decl(&card).unwrap().open_placement, None);
    card.action_kind = AddHandlerActionKind::OpenSurface;
    assert_eq!(
        build_add_handler_decl(&card).unwrap().open_placement,
        card.placement
    );
}
